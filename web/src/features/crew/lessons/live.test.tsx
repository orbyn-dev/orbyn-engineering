import { readFileSync } from "node:fs";
import { join } from "node:path";
import { useState } from "react";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { useWorkspace } from "../../../product/state/workspace";
import { useConnection } from "../../../product/state/connection";
import { ReadError, useReadRetryFocus } from "./LessonParts";
import { LiveLessons } from "./LiveLessons";
import { bodyOf, lesson, list, project, stubFetch, writes, type Answer, type Call } from "./support";

let calls: Call[] = [];
let answers: { preview?: Answer; projects?: Answer; list?: Answer; hidden?: Answer; settings?: Answer };

beforeEach(() => {
  calls = [];
  useConnection.setState({ crewPreview: true });
  answers = {
    preview: { status: 200, body: { enabled: true } },
    projects: { status: 200, body: [project] },
    list: { status: 200, body: list() },
  };
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  stubFetch(answers, calls);
});

const intro =
  "Learned on this device from repeated failures, confirmed escapes or reverts, and your corrections. Read, edit, toggle, promote, or delete any lesson.";

describe("the lessons list on the real route", () => {
  it("draws nothing and reads no lessons route while Crew Preview is off", async () => {
    useConnection.setState({ crewPreview: false });
    const { container } = render(<LiveLessons view="list" />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
    expect(calls.some(({ url }) => url.includes("/api/crew/preview"))).toBe(false);
    expect(calls.some(({ url }) => url.includes("/api/crew/lessons"))).toBe(false);
  });

  it("UX-510: explains unavailable Lessons on 404 not_found with return path and no creation controls", async () => {
    answers.list = { status: 404, body: { code: "not_found", message: "Not found" } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" initial="p-app" />);
    expect(await screen.findByRole("heading", { name: "Lessons aren’t available on this service" })).toBeVisible();
    expect(screen.getByRole("status")).toHaveTextContent("This service doesn’t include the Lessons feature yet.");
    expect(screen.queryByRole("button", { name: "Add a lesson" })).toBeNull();
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByText("Nothing learned yet")).toBeNull();
    expect(screen.queryByText("Can’t read the lessons")).toBeNull();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Back to Crew" }));
    expect(window.location.hash).toBe("#/settings/crew?repo=p-app");
  });

  it("groups the list by scope with its counts, and carries its intro and banner words", async () => {
    render(<LiveLessons view="list" initial="p-app" />);
    expect(await screen.findByRole("heading", { name: /^This repository · orbyn-engineering/ })).toBeInTheDocument();
    expect(screen.getByText("All repositories", { selector: ".cx-apchip" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: /^All repositories/ })).toBeInTheDocument();
    expect(screen.getByText("1 of 50")).toBeInTheDocument();
    expect(screen.getByText("1 of 20")).toBeInTheDocument();
    expect(screen.getByText(intro)).toBeInTheDocument();
    expect(screen.getByText("Lessons are data, not rules.")).toBeInTheDocument();
    expect(
      screen.getByText(/Workers receive up to 5 lessons as brief text after routing\./),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/routers, scores, verifiers, keys, leases, budgets, and checks never read them\./),
    ).toBeInTheDocument();
    // The source word, what each lesson reached, and its scope chip are the read's own facts.
    expect(screen.getByText("Repeated failure")).toBeInTheDocument();
    expect(screen.getByText("Revert")).toBeInTheDocument();
    expect(screen.getByText(/Used in 3 briefs · last /)).toBeInTheDocument();
    expect(screen.getByText("Not used yet")).toBeInTheDocument();
    expect(screen.getByText("This repository", { selector: ".cx-apchip" })).toBeInTheDocument();
    expect(screen.getByText("All repositories", { selector: ".cx-apchip" })).toBeInTheDocument();
    expect(screen.queryByText("Preview")).toBeNull();
    expect(screen.getByRole("switch", { name: "Use lessons in orbyn-engineering" })).toHaveClass("native-toggle-track");
  });

  it("names a confirmed escape in the list as its card does", async () => {
    answers.list = {
      status: 200,
      body: list({ counts: { active: 1, disabled: 0, hidden: 0 }, lessons: [lesson({ source: "escape" })] }),
    };
    render(<LiveLessons view="list" initial="p-app" />);
    expect(await screen.findByText("Confirmed escape")).toBeInTheDocument();
    expect(screen.queryByText("Escape")).toBeNull();
  });

  it("keeps the head and the banner while loading, and draws no changing control", async () => {
    answers.list = "never";
    render(<LiveLessons view="list" />);
    expect(await screen.findByText("Lessons are data, not rules.")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Reading lessons");
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByRole("button", { name: "Add a lesson" })).toBeNull();
  });

  it("reads under the Hidden filter and says why a lesson is hidden", async () => {
    answers.list = { status: 200, body: list({ counts: { active: 2, disabled: 0, hidden: 1 } }) };
    answers.hidden = {
      status: 200,
      body: list({
        counts: { active: 1, disabled: 0, hidden: 1 },
        lessons: [lesson({ id: "les-hidden", text: "A hidden lesson", hidden_by_cap: true, in_next_brief: false })],
      }),
    };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    await user.click(await screen.findByRole("button", { name: "Hidden (over 50) · 1" }));
    await waitFor(() =>
      expect(calls.some(({ url }) => url.includes("/api/crew/lessons?") && url.includes("filter=hidden"))).toBe(true),
    );
    expect(await screen.findByText("A hidden lesson")).toBeInTheDocument();
    expect(screen.getByText("Hidden: over the limit, never used.")).toBeInTheDocument();
  });

  it("sends the switch's PUT once per own click, with the repository and the chosen value", async () => {
    answers.settings = { status: 200, body: { repo: "p-app", use_lessons: false } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    const control = await screen.findByRole("switch", { name: "Use lessons in orbyn-engineering" });
    expect(control).toBeChecked();
    await user.click(control);
    await waitFor(() => expect(writes(calls, "PUT")).toHaveLength(1));
    expect(writes(calls, "PUT")[0]?.url).toBe("/api/crew/lessons/settings");
    expect(bodyOf(writes(calls, "PUT")[0]?.init)).toEqual({ repo: "p-app", use_lessons: false });
    await waitFor(() => expect(control).not.toBeChecked());
    await user.click(control);
    await waitFor(() => expect(writes(calls, "PUT")).toHaveLength(2));
    expect(bodyOf(writes(calls, "PUT")[1]?.init)).toEqual({ repo: "p-app", use_lessons: true });
  });

  it("keeps the old value when the switch is refused, and says why", async () => {
    answers.settings = { status: 500, body: { code: "internal", message: "The switch could not be saved." } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    const control = await screen.findByRole("switch", { name: "Use lessons in orbyn-engineering" });
    await user.click(control);
    expect(await screen.findByText("Can’t save the setting: The switch could not be saved.")).toBeInTheDocument();
    expect(control).toBeChecked();
    expect(writes(calls, "PUT")).toHaveLength(1);
  });

  it("keeps every row readable with the switch off", async () => {
    answers.list = { status: 200, body: list({ use_lessons: false, counts: { active: 2, disabled: 1, hidden: 0 }, lessons: [lesson({ state: "disabled", text: "Off but readable" })] }) };
    render(<LiveLessons view="list" />);
    expect(await screen.findByRole("switch", { name: "Use lessons in orbyn-engineering" })).not.toBeChecked();
    expect(screen.getByText("Off but readable")).toBeInTheDocument();
    expect(screen.getByText("Off", { selector: ".cx-apchip" })).toBeInTheDocument();
  });

  it("says what an empty list means, and offers the Add a lesson button", async () => {
    answers.list = { status: 200, body: list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] }) };
    render(<LiveLessons view="list" />);
    expect(await screen.findByText("Nothing learned yet")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add a lesson" })).toBeVisible();
  });

  it("says No hidden lessons when the Hidden filter is empty", async () => {
    answers.list = { status: 200, body: list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] }) };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    await user.click(await screen.findByRole("button", { name: "Hidden (over 50) · 0" }));
    expect(await screen.findByText("No hidden lessons")).toBeInTheDocument();
  });

  it("fails in one red banner that changes nothing, and Try again reads the list again", async () => {
    answers.list = { status: 500, body: { code: "unreadable", message: "The lessons on this device can’t be read." } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    expect(await screen.findByText("Can’t read the lessons")).toBeInTheDocument();
    expect(screen.getByText(/Nothing was changed\./)).toBeInTheDocument();
    expect(screen.getByText(/unreadable: The lessons on this device can’t be read\./)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy the error" })).toBeInTheDocument();
    answers.list = { status: 200, body: list() };
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: /^This repository · orbyn-engineering/ })).toBeInTheDocument();
    expect(calls.filter(({ url }) => url.includes("/api/crew/lessons?"))).toHaveLength(2);
  });

  it("names a row and opens its card with the id and the repository in the address", async () => {
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    await screen.findByRole("heading", { name: /^This repository · orbyn-engineering/ });
    await user.click(screen.getAllByRole("button", { name: /^Open lesson:/ })[0]!);
    expect(window.location.hash).toBe("#/settings/crew/lessons/lesson?repo=p-app&id=les-1");
  });

  it("UX-573: keyboard Try again restores focus and keeps Tab logical on empty recovery", async () => {
    answers.list = { status: 503, body: { code: "temporarily_unavailable", message: "Service unavailable." } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    answers.list = { status: 200, body: list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] }) };
    await user.keyboard("{Enter}");
    expect(await screen.findByText("Nothing learned yet")).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Use lessons in orbyn-engineering" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "All lessons" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Hidden (over 50) · 0" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Add a lesson" })).toHaveFocus();
  });

  it("UX-573: keyboard Try again restores focus and keeps Tab logical on populated recovery", async () => {
    answers.list = { status: 503, body: { code: "temporarily_unavailable", message: "Service unavailable." } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    answers.list = { status: 200, body: list() };
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: /^This repository · orbyn-engineering/ })).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Use lessons in orbyn-engineering" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "All lessons" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Hidden (over 50) · 0" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Add a lesson" })).toHaveFocus();
    await user.tab();
    expect(screen.getAllByRole("button", { name: /^Open lesson:/ })[0]).toHaveFocus();
  });

  it("UX-573: keeps focus on Try again across repeated failures until recovery", async () => {
    answers.list = { status: 503, body: { code: "temporarily_unavailable", message: "First failure." } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();

    answers.list = { status: 503, body: { code: "temporarily_unavailable", message: "Second failure." } };
    await user.keyboard("{Enter}");
    expect(await screen.findByText(/Second failure\./)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();

    answers.list = { status: 200, body: list() };
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: /^This repository · orbyn-engineering/ })).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Use lessons in orbyn-engineering" })).toHaveFocus();
  });

  it.each(["recover", "fail"] as const)(
    "UX-573: preserves deliberate focus move away during delayed retry (%s)",
    async (outcome) => {
      const otherProject = { ...project, id: "p-docs", name: "orbyn-docs" };
      useWorkspace.setState({ projects: { data: [project, otherProject], loading: false, error: null } });
      answers.projects = { status: 200, body: [project, otherProject] };
      answers.list = { status: 503, body: { code: "temporarily_unavailable", message: "Initial failure." } };
      const user = userEvent.setup();
      render(<LiveLessons view="list" initial="p-app" />);
      const retry = await screen.findByRole("button", { name: "Try again" });

      const realFetch = vi.mocked(fetch).getMockImplementation()!;
      let resolveDelayed!: (response: Response) => void;
      vi.mocked(fetch).mockImplementation((input, init) => {
        if (String(input).includes("/api/crew/lessons?")) {
          return new Promise<Response>((resolve) => {
            resolveDelayed = resolve;
          });
        }
        return realFetch(input, init);
      });

      retry.focus();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(resolveDelayed).toBeTypeOf("function"));

      const projectBtn = screen.getByRole("button", { name: "orbyn-engineering" });
      await user.tab({ shift: true });
      await user.tab({ shift: true });
      expect(projectBtn).toHaveFocus();

      await act(async () => {
        resolveDelayed(
          new Response(
            JSON.stringify(
              outcome === "recover"
                ? list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] })
                : { code: "temporarily_unavailable", message: "Delayed failure." },
            ),
            { status: outcome === "recover" ? 200 : 503 },
          ),
        );
      });

      if (outcome === "recover") {
        expect(await screen.findByText("Nothing learned yet")).toBeInTheDocument();
      } else {
        expect(await screen.findByText(/Delayed failure\./)).toBeInTheDocument();
      }
      expect(projectBtn).toHaveFocus();
    },
  );

  it("UX-573: does not yank focus back after pointerdown on whitespace outside the banner", async () => {
    answers.list = { status: 503, body: { code: "temporarily_unavailable", message: "Initial failure." } };
    const user = userEvent.setup();
    render(<LiveLessons view="list" initial="p-app" />);
    const retry = await screen.findByRole("button", { name: "Try again" });

    const realFetch = vi.mocked(fetch).getMockImplementation()!;
    let resolveDelayed!: (response: Response) => void;
    vi.mocked(fetch).mockImplementation((input, init) => {
      if (String(input).includes("/api/crew/lessons?")) {
        return new Promise<Response>((resolve) => { resolveDelayed = resolve; });
      }
      return realFetch(input, init);
    });

    retry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(resolveDelayed).toBeTypeOf("function"));
    await user.click(screen.getByText("Lessons are data, not rules."));
    expect(document.activeElement).toBe(document.body);

    await act(async () => {
      resolveDelayed(new Response(JSON.stringify(list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] })), { status: 200 }));
    });
    expect(await screen.findByText("Nothing learned yet")).toBeInTheDocument();
    expect(document.activeElement).toBe(document.body);
  });

  it("UX-573: restores focus to Try again on batched repeated failure without refreshing commit", async () => {
    function Harness() {
      const [failure, setFailure] = useState(() => new ApiFailure("unavailable", "First", 503));
      const rf = useReadRetryFocus({
        isError: true,
        refreshing: false,
        error: failure,
        onRetry: () => {
          retryRefBlur();
          setFailure(new ApiFailure("unavailable", "Second", 503));
        },
        onRecover: () => undefined,
      });
      const retryRefBlur = () => rf.retryRef.current?.blur();
      return <ReadError failure={failure} onRetry={rf.handleRetry} bannerRef={rf.bannerRef} retryRef={rf.retryRef} />;
    }
    const user = userEvent.setup();
    render(<Harness />);
    const retry = screen.getByRole("button", { name: "Try again" });
    retry.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByText(/Second/)).toBeInTheDocument();
    expect(retry).toHaveFocus();
  });

  it.each(["skills", "rules"] as const)(
    "UX-618: reveals clipped Add a lesson and outline under zoom 1.25 after empty %s retry",
    async (kind) => {
      await withZoomViewport(1.25, 844, async () => {
        const ctl = mockProposalRetry(kind);
        const user = userEvent.setup();
        const { container } = renderScrollableLessons();
        const scroller = mockScroller(container, { initialTop: 100, clientHeight: 704, scrollHeight: 900, top: 175, height: 880 });
        const addBtn = await screen.findByRole("button", { name: "Add a lesson" });
        addBtn.getBoundingClientRect = () => rectOf(45, 800 - (scroller.getTop() - 100) * 1.25, 130, 55);

        const retry = await screen.findByRole("button", { name: "Try again" });
        retry.focus();
        ctl.setFail(false);
        await user.keyboard("{Enter}");

        await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull());
        expect(addBtn).toHaveFocus();
        expect(scroller.getTop()).toBeCloseTo(120.8, 2);
        expect(addBtn.getBoundingClientRect().bottom).toBeCloseTo(829, 1);
      });
    },
  );

  it("UX-618: skips scrolling when Add a lesson is already visible and reveals when clipped above scroller", async () => {
    await withZoomViewport(1.25, 844, async () => {
      const ctl = mockProposalRetry("skills");
      const user = userEvent.setup();
      const first = renderScrollableLessons();
      const scroller = mockScroller(first.container, { initialTop: 100, clientHeight: 704, scrollHeight: 900, top: 175, height: 669 });
      const addBtn = await screen.findByRole("button", { name: "Add a lesson" });
      addBtn.getBoundingClientRect = () => rectOf(45, 589, 130, 55);
      (await screen.findByRole("button", { name: "Try again" })).focus();
      ctl.setFail(false);
      await user.keyboard("{Enter}");
      await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull());
      expect(addBtn).toHaveFocus();
      expect(scroller.getTop()).toBe(100);
      first.unmount();

      ctl.setFail(true);
      const second = renderScrollableLessons();
      const scrollerAbove = mockScroller(second.container, { initialTop: 200, clientHeight: 535, scrollHeight: 900, top: 175, height: 669 });
      const addAbove = await screen.findByRole("button", { name: "Add a lesson" });
      addAbove.getBoundingClientRect = () => rectOf(45, 130 - (scrollerAbove.getTop() - 200) * 1.25, 130, 55);
      (await screen.findByRole("button", { name: "Try again" })).focus();
      ctl.setFail(false);
      await user.keyboard("{Enter}");
      await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull());
      expect(addAbove).toHaveFocus();
      expect(scrollerAbove.getTop()).toBeCloseTo(152, 2);
      expect(addAbove.getBoundingClientRect().top).toBeCloseTo(190, 1);
    });
  });

  it("UX-618: preserves scroll and focus when moving focus away while retry is pending and falls back to scrollIntoView when scroller is maxed", async () => {
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    try {
      await withZoomViewport(1.25, 844, async () => {
        const ctl = mockDelayedProposalRetry();
        const user = userEvent.setup();
        const first = renderScrollableLessons();
        const scroller = mockScroller(first.container, { initialTop: 100, clientHeight: 704, scrollHeight: 900, top: 175, height: 880 });
        const addBtn = await screen.findByRole("button", { name: "Add a lesson" });
        addBtn.getBoundingClientRect = () => rectOf(45, 800, 130, 55);
        (await screen.findByRole("button", { name: "Try again" })).focus();
        ctl.arm();
        await user.keyboard("{Enter}");
        await waitFor(() => expect(ctl.hasPending()).toBe(true));

        const allLessonsBtn = screen.getByRole("button", { name: "All lessons" });
        allLessonsBtn.focus();
        await act(async () => ctl.resolveEmpty());
        await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull());
        expect(allLessonsBtn).toHaveFocus();
        expect(scroller.getTop()).toBe(100);
        expect(scrollIntoView).not.toHaveBeenCalled();
        first.unmount();
        ctl.disarm();

        const maxed = renderScrollableLessons();
        mockScroller(maxed.container, { initialTop: 196, clientHeight: 704, scrollHeight: 900, top: 175, height: 880 });
        const addMaxed = await screen.findByRole("button", { name: "Add a lesson" });
        addMaxed.getBoundingClientRect = () => rectOf(45, 800, 130, 55);
        (await screen.findByRole("button", { name: "Try again" })).focus();
        ctl.arm();
        await user.keyboard("{Enter}");
        await waitFor(() => expect(ctl.hasPending()).toBe(true));
        await act(async () => ctl.resolveEmpty());
        await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull());
        expect(addMaxed).toHaveFocus();
        expect(scrollIntoView).toHaveBeenCalledTimes(1);
        expect(scrollIntoView.mock.instances[0]).toBe(addMaxed);
        expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
        expect(readFileSync(join(import.meta.dirname, "lessons.css"), "utf8")).toMatch(
          /\.cx-lspage :is\(button, a, \[tabindex="-1"\]\)\s*\{\s*scroll-margin-block:\s*12px;/,
        );
      });
    } finally {
      scrollIntoView.mockRestore();
    }
  });
});

function rectOf(left: number, top: number, width: number, height: number): DOMRect {
  return { x: left, y: top, left, top, width, height, right: left + width, bottom: top + height, toJSON: () => ({}) } as DOMRect;
}

async function withZoomViewport(scale: number, innerHeight: number, run: () => Promise<void>) {
  const prevZoom = document.documentElement.style.getPropertyValue("zoom");
  const prevHeight = window.innerHeight;
  document.documentElement.style.setProperty("zoom", String(scale));
  Object.defineProperty(window, "innerHeight", { configurable: true, value: innerHeight });
  try {
    await run();
  } finally {
    document.documentElement.style.setProperty("zoom", prevZoom);
    Object.defineProperty(window, "innerHeight", { configurable: true, value: prevHeight });
  }
}

function renderScrollableLessons() {
  return render(
    <div className="settings-scroll" style={{ overflowY: "auto" }}>
      <LiveLessons view="list" initial="p-app" />
    </div>,
  );
}

function mockScroller(
  container: HTMLElement,
  opts: { initialTop: number; clientHeight: number; scrollHeight: number; top: number; height: number },
) {
  const el = container.querySelector<HTMLElement>(".settings-scroll")!;
  let scrollTop = opts.initialTop;
  Object.defineProperty(el, "clientHeight", { configurable: true, value: opts.clientHeight });
  Object.defineProperty(el, "scrollHeight", { configurable: true, value: opts.scrollHeight });
  Object.defineProperty(el, "scrollTop", {
    configurable: true,
    get: () => scrollTop,
    set: (next: number) => { scrollTop = next; },
  });
  el.getBoundingClientRect = () => rectOf(0, opts.top, 320, opts.height);
  return { getTop: () => scrollTop };
}

function requestUrl(input: RequestInfo | URL): string {
  return typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
}

function mockProposalRetry(kind: "skills" | "rules") {
  answers.list = { status: 200, body: list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] }) };
  let shouldFail = true;
  const realFetch = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation((input, init) => {
    const url = requestUrl(input);
    const match = kind === "skills" ? url.includes("/api/crew/skill-proposals") : url.includes("/rule-proposals");
    if (match) {
      if (shouldFail) return Promise.resolve(new Response(JSON.stringify({ code: "temporarily_unavailable", message: "Unavailable." }), { status: 503 }));
      return Promise.resolve(new Response(JSON.stringify(kind === "skills" ? { proposals: [] } : { project_id: "p-app", proposals: [] }), { status: 200 }));
    }
    return realFetch(input, init);
  });
  return { setFail: (next: boolean) => { shouldFail = next; } };
}

function mockDelayedProposalRetry() {
  answers.list = { status: 200, body: list({ counts: { active: 0, disabled: 0, hidden: 0 }, lessons: [] }) };
  let armed = false;
  let resolveDelayed: ((response: Response) => void) | null = null;
  const realFetch = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation((input, init) => {
    if (requestUrl(input).includes("/api/crew/skill-proposals")) {
      if (!armed) {
        return Promise.resolve(new Response(JSON.stringify({ code: "temporarily_unavailable", message: "Unavailable." }), { status: 503 }));
      }
      return new Promise<Response>((resolve) => { resolveDelayed = resolve; });
    }
    return realFetch(input, init);
  });
  return {
    arm: () => { armed = true; },
    disarm: () => { armed = false; resolveDelayed = null; },
    hasPending: () => typeof resolveDelayed === "function",
    resolveEmpty: () => {
      const resolve = resolveDelayed;
      resolveDelayed = null;
      resolve?.(new Response(JSON.stringify({ proposals: [] }), { status: 200 }));
    },
  };
}
