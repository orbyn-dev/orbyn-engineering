import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { PullsToolbar } from "./PullsToolbar";
import { defaultSort, noFilters, pullData, type PullData, type PullFilters } from "../model/pullModel";

function Harness({
  initial = noFilters,
  onQuery,
  phone = false,
  oneRepo = true,
  has = pullData,
  loading = false,
  requesters,
  viewer,
}: {
  initial?: PullFilters;
  onQuery?(query: string): void;
  phone?: boolean;
  oneRepo?: boolean;
  has?: PullData;
  loading?: boolean;
  requesters?: string[];
  viewer?: string | null;
}) {
  const [filters, setFilters] = useState(initial);
  const [sort, setSort] = useState(defaultSort);
  const [text, setText] = useState("");
  const [tokens, setTokens] = useState<string[]>([]);
  return (
    <PullsToolbar
      openCount={4}
      draftCount={1}
      loading={loading}
      filters={filters}
      onFilters={setFilters}
      sort={sort}
      onSort={setSort}
      text={text}
      onText={setText}
      tokens={tokens}
      onTokens={setTokens}
      onSubmit={(query) => onQuery?.(query)}
      projects={[{ id: "p", name: "orbyn-engineering", color: "blue", count: 2 }]}
      allCount={2}
      authors={["ada", "grace"]}
      labels={[{ name: "bug", count: 3 }]}
      shown={2}
      phone={phone}
      oneRepo={oneRepo}
      has={has}
      requesters={requesters}
      viewer={viewer}
    />
  );
}

const field = () => screen.getByRole("textbox", { name: "Search pull requests" });

describe("pull requests toolbar", () => {
  it("pr-tb-search: turns a typed label:bug into a removable token inside the one field", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.type(field(), "label:bug login");
    expect(screen.getByRole("button", { name: "Remove label:bug" })).toBeInTheDocument();
    expect(field()).toHaveValue("login");
    expect(screen.getByRole("button", { name: "Clear search" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Remove label:bug" }));
    expect(screen.queryByRole("button", { name: "Remove label:bug" })).not.toBeInTheDocument();
  });

  it("counts only the filters that are not defaults", () => {
    const { unmount } = render(<Harness />);
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
    unmount();
    render(<Harness initial={{ ...noFilters, review: ["approved"], checks: ["failing"] }} />);
    expect(screen.getByRole("button", { name: "Filters · 2" })).toBeInTheDocument();
  });

  it("pr-tb-chips: removes one filter from its chip and all of them with Clear all", async () => {
    const user = userEvent.setup();
    render(<Harness initial={{ ...noFilters, review: ["approved"], checks: ["failing"] }} />);
    await user.click(screen.getByRole("button", { name: "Remove filter Checks: failing" }));
    expect(screen.getByRole("button", { name: "Filters · 1" })).toBeInTheDocument();
    expect(screen.queryByText("Checks: failing")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Clear all" }));
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
  });

  it("UX-557: restores focus to Filters when Clear all unmounts the chip row without stealing deliberate focus", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<Harness initial={{ ...noFilters, review: ["approved"], checks: ["failing"] }} />);
    const clearAll = screen.getByRole("button", { name: "Clear all" });
    clearAll.focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("group", { name: "Active filters" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filters" })).toHaveFocus();
    unmount();

    // Pointer click while focus is deliberately on search does not steal focus.
    render(<Harness initial={{ ...noFilters, checks: ["failing"] }} />);
    field().focus();
    fireEvent.click(screen.getByRole("button", { name: "Clear all" }));
    expect(field()).toHaveFocus();
  });

  it("focuses the search on / and clears it on Escape", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.keyboard("/");
    expect(field()).toHaveFocus();
    await user.keyboard("label:bug login");
    await user.keyboard("{Escape}");
    expect(field()).toHaveValue("");
    expect(screen.queryByRole("button", { name: "Remove label:bug" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Clear search" })).not.toBeInTheDocument();
  });

  it("pr-tb-author, pr-tb-author-none: says who matches, or that no one does, under the Author search", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("button", { name: "Filters" }));
    await user.type(screen.getByRole("combobox", { name: "Search people" }), "gr");
    expect(screen.getByRole("option", { name: /grace/ })).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Remove author grace" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Search people" })).toHaveFocus();
    await user.clear(screen.getByRole("combobox", { name: "Search people" }));
    await user.type(screen.getByRole("combobox", { name: "Search people" }), "ril");
    expect(screen.getByText("No one matches “ril”")).toBeInTheDocument();
  });

  it("hides what the data cannot support yet, and draws it in place once it can", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<Harness />);
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.queryByRole("checkbox", { name: "Needs my review" })).not.toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: "Me" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: /^Sort:/ }));
    expect(screen.queryByRole("menuitemradio", { name: "Most comments" })).not.toBeInTheDocument();
    unmount();

    render(<Harness has={{ reviewRequests: true, viewerLogin: true, commentCount: true, createdAt: false }} />);
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.getByRole("checkbox", { name: "Needs my review" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Me" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: /^Sort:/ }));
    expect(screen.getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Updated", "Created", "Most comments", "Oldest"]);
  });

  it("offers Created and Oldest for one repository and not across several", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<Harness oneRepo={false} />);
    await user.click(screen.getByRole("button", { name: /^Sort:/ }));
    expect(screen.getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Updated"]);
    unmount();
    render(<Harness oneRepo />);
    await user.click(screen.getByRole("button", { name: /^Sort:/ }));
    expect(screen.getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Updated", "Created", "Oldest"]);
  });
});

it("pr-tb-loading: reads the Open and Drafts counts as an ellipsis while the list loads, never 0", () => {
  render(<Harness loading />);
  expect(screen.getByRole("button", { name: "Open · \u2026" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Drafts · \u2026" })).toBeInTheDocument();
});

describe("Filters popover focus", () => {
  const stops = (panel: HTMLElement) =>
    [...panel.querySelectorAll<HTMLElement>('button, input:not([type="hidden"]), select, textarea, [tabindex]')].filter(
      (element) => element.tabIndex >= 0 && !(element as HTMLButtonElement).disabled,
    );
  async function open() {
    const user = userEvent.setup();
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "Filters" });
    await user.click(trigger);
    return { user, trigger, panel: screen.getByRole("dialog", { name: "Filters" }) };
  }

  it("Tab on the last field closes it and moves focus after the trigger", async () => {
    const { user, trigger, panel } = await open();
    stops(panel).at(-1)!.focus();
    await user.keyboard("{Tab}");
    expect(panel).toHaveAttribute("inert");
    expect(document.activeElement).not.toBe(trigger);
    expect(panel.contains(document.activeElement)).toBe(false);
    expect(trigger.compareDocumentPosition(document.activeElement!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("Tab walks the fields in order without closing", async () => {
    const { user, panel } = await open();
    const fields = stops(panel);
    fields[0]!.focus();
    await user.keyboard("{Tab}");
    expect(panel).not.toHaveAttribute("inert");
    expect(document.activeElement).toBe(fields[1]);
  });

  it("Shift+Tab on the first field goes to the trigger and keeps it open; a second one closes it", async () => {
    const { user, trigger, panel } = await open();
    stops(panel)[0]!.focus();
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(trigger).toHaveFocus();
    expect(panel).not.toHaveAttribute("inert");
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(panel).toHaveAttribute("inert");
    expect(trigger.compareDocumentPosition(document.activeElement!) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
  });

  it("Escape closes it and returns focus to the trigger", async () => {
    const { user, trigger, panel } = await open();
    await user.keyboard("{Escape}");
    expect(panel).toHaveAttribute("inert");
    expect(trigger).toHaveFocus();
  });

  it("an OS window blur does not close it", async () => {
    const { panel } = await open();
    fireEvent.blur(window);
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(panel).not.toHaveAttribute("inert");
    expect(panel).not.toHaveAttribute("data-closing");
    await waitFor(() => expect(screen.getByRole("dialog", { name: "Filters" })).toBeInTheDocument());
  });

  it("keeps the desktop Filters popover open when toggling multiple filters resizes its trigger, while preserving Escape, outside-click, and viewport resize dismissal (UX-267)", async () => {
    const callbacks = new Set<() => void>();
    vi.stubGlobal("ResizeObserver", class {
      private cb: () => void;
      constructor(cb: () => void) { this.cb = cb; callbacks.add(cb); }
      observe() {}
      disconnect() { callbacks.delete(this.cb); }
    });
    const notifyResize = () => act(() => { for (const cb of [...callbacks]) cb(); });
    try {
      const user = userEvent.setup();
      render(<Harness />);
      const trigger = screen.getByRole("button", { name: "Filters" });
      vi.spyOn(trigger, "getBoundingClientRect").mockImplementation(() => {
        const text = trigger.textContent ?? "";
        const width = text.includes("· 2") ? 112 : text.includes("· 1") ? 104 : 84;
        return new DOMRect(900 - width, 64, width, 28);
      });

      await user.click(trigger);
      const panel = screen.getByRole("dialog", { name: "Filters" });

      await user.click(within(panel).getByRole("checkbox", { name: "Approved" }));
      notifyResize();
      expect(trigger).toHaveTextContent("Filters · 1");
      expect(panel).not.toHaveAttribute("inert");
      expect(panel).not.toHaveAttribute("data-closing");
      expect(within(panel).getByRole("checkbox", { name: "Approved" })).toHaveAttribute("aria-checked", "true");

      await user.click(within(panel).getByRole("checkbox", { name: "Failing" }));
      notifyResize();
      expect(trigger).toHaveTextContent("Filters · 2");
      expect(panel).not.toHaveAttribute("inert");
      expect(panel).not.toHaveAttribute("data-closing");
      expect(within(panel).getByRole("checkbox", { name: "Failing" })).toHaveAttribute("aria-checked", "true");

      // Escape still closes it.
      await user.keyboard("{Escape}");
      expect(panel).toHaveAttribute("inert");
      await waitFor(() => expect(document.querySelector(".pulls-pop")).toBeNull());

      // Outside click still closes it.
      await user.click(trigger);
      const panel2 = screen.getByRole("dialog", { name: "Filters" });
      fireEvent.pointerDown(document.body);
      expect(panel2).toHaveAttribute("inert");
      await waitFor(() => expect(document.querySelector(".pulls-pop")).toBeNull());

      // Real viewport resize still closes it.
      await user.click(trigger);
      const panel3 = screen.getByRole("dialog", { name: "Filters" });
      fireEvent(window, new Event("resize"));
      expect(panel3).toHaveAttribute("inert");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("offers Review requested from with Me and the people asked, once reviews are known, and chips the choice", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<Harness requesters={["riley"]} viewer="me" />);
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.queryByRole("checkbox", { name: "Me" })).not.toBeInTheDocument();
    unmount();

    render(<Harness has={{ reviewRequests: true, viewerLogin: true, commentCount: false, createdAt: false }} requesters={["riley"]} viewer="me" />);
    await user.click(screen.getByRole("button", { name: "Filters" }));
    expect(screen.getByText("Review requested from")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Me" })).toBeInTheDocument();
    await user.click(screen.getByRole("checkbox", { name: "riley" }));
    await user.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: "Remove filter Review requested from: riley" })).toBeInTheDocument();
  });
});

describe("the toolbar frames", () => {
  const all: PullData = { reviewRequests: true, viewerLogin: true, commentCount: true, createdAt: false };

  it("pr-tb-default: the bar reads Open · 4, Drafts · 1, Merged and Closed, a search with its / hint, All projects, Filters and Sort: Updated, with no chip row", () => {
    render(<Harness />);
    const pills = within(screen.getByRole("group", { name: "Quick filters" })).getAllByRole("button");
    expect(pills.map((pill) => pill.textContent)).toEqual(["Open · 4", "Drafts · 1", "Merged", "Closed"]);
    expect(pills[0]).toHaveAttribute("aria-pressed", "true");
    expect(field()).toHaveAttribute("placeholder", "Search, or label:bug");
    expect(document.querySelector(".pulls-inp kbd")).toHaveTextContent("/");
    expect(screen.getByRole("button", { name: "All projects" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sort: Updated" })).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Active filters" })).not.toBeInTheDocument();
  });

  it("pr-tb-filters: the Filters popover groups State, Draft, Review, Review requested from, Checks, Author and Label, with Clear all and the active count", async () => {
    const user = userEvent.setup();
    render(<Harness has={all} viewer="me" initial={{ ...noFilters, review: ["review_required"], checks: ["failing"] }} />);
    expect(screen.getByRole("button", { name: "Filters · 2" })).toBeInTheDocument();
    const chips = within(screen.getByRole("group", { name: "Active filters" }));
    expect(chips.getByText("Review: needs my review")).toBeInTheDocument();
    expect(chips.getByText("Checks: failing")).toBeInTheDocument();
    expect(chips.getByRole("button", { name: "Clear all" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Filters · 2" }));
    const panel = within(screen.getByRole("dialog", { name: "Filters" }));
    for (const heading of ["State", "Draft", "Review", "Review requested from", "Checks", "Author", "Label"]) expect(panel.getByText(heading)).toBeInTheDocument();
    for (const name of ["Open", "Closed", "Merged", "Needs my review", "Approved", "Changes requested", "Me", "Passing", "Failing", "Running"]) {
      expect(panel.getByRole("checkbox", { name })).toBeInTheDocument();
    }
    expect(panel.getByRole("checkbox", { name: "Needs my review" })).toBeChecked();
    expect(panel.getByRole("checkbox", { name: "Failing" })).toBeChecked();
    expect(panel.getAllByRole("radio", { name: /^(Include|Exclude|Only)$/ })).toHaveLength(3);
    expect(panel.getByRole("radio", { name: "Anyone" })).toBeInTheDocument();
    expect(panel.getByRole("combobox", { name: "Search people" })).toBeInTheDocument();
    expect(panel.getByRole("textbox", { name: "Search labels" })).toBeInTheDocument();
    expect(panel.getByRole("checkbox", { name: /^bug/ })).toHaveTextContent("3");
    expect(panel.getByRole("button", { name: "Clear all" })).toBeInTheDocument();
    expect(panel.getByText("2 active")).toBeInTheDocument();
  });

  it("pr-tb-sort: the Sort menu names the current sort on its button, offers the sorts, and Direction", async () => {
    const user = userEvent.setup();
    render(<Harness has={all} />);
    await user.click(screen.getByRole("button", { name: "Sort: Updated" }));
    const menu = within(screen.getByRole("menu", { name: "Sort" }));
    expect(menu.getByText("Sort by")).toBeInTheDocument();
    expect(menu.getByText("Direction")).toBeInTheDocument();
    expect(menu.getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["Updated", "Created", "Most comments", "Oldest"]);
    expect(menu.getByRole("menuitemradio", { name: "Updated" })).toHaveAttribute("aria-checked", "true");
    // The frame says Newest and Oldest; the app says Newest first and Oldest first.
    expect(menu.getByRole("radio", { name: "Newest first" })).toHaveAttribute("aria-checked", "true");
    expect(menu.getByRole("radio", { name: "Oldest first" })).toBeInTheDocument();
    await user.click(menu.getByRole("menuitemradio", { name: "Most comments" }));
    expect(screen.getByRole("button", { name: "Sort: Most comments" })).toBeInTheDocument();
  });

  it("pr-tb-project: the Project menu lists All projects with the total and each project with its count, and choosing one names it on the button", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("button", { name: "All projects" }));
    const menu = within(screen.getByRole("menu", { name: "Project" }));
    expect(menu.getByText("Project")).toBeInTheDocument();
    expect(menu.getByRole("menuitemradio", { name: /^All projects/ })).toHaveAttribute("aria-checked", "true");
    expect(menu.getByRole("menuitemradio", { name: /^All projects/ })).toHaveTextContent("2");
    expect(menu.getByRole("menuitemradio", { name: /^orbyn-engineering/ })).toHaveTextContent("2");
    await user.click(menu.getByRole("menuitemradio", { name: /^orbyn-engineering/ }));
    expect(screen.getByRole("button", { name: "orbyn-engineering" })).toBeInTheDocument();
  });

  it("pr-tb-phone: on a phone the Filters sheet carries its header, every group, a sticky footer with Clear all and the live count", async () => {
    const user = userEvent.setup();
    render(<Harness phone />);
    expect(field()).toHaveAttribute("placeholder", "Search, or label:bug");
    await user.click(screen.getByRole("button", { name: "Filters" }));
    const sheet = within(screen.getByRole("dialog", { name: "Filters" }));
    expect(sheet.getByRole("button", { name: "Close filters" })).toBeInTheDocument();
    for (const heading of ["State", "Draft", "Review", "Checks", "Author", "Label"]) expect(sheet.getByText(heading)).toBeInTheDocument();
    expect(sheet.getByRole("combobox", { name: "Search people" })).toBeInTheDocument();
    expect(sheet.getByRole("textbox", { name: "Search labels" })).toBeInTheDocument();
    expect(sheet.getByRole("button", { name: "Clear all" })).toBeInTheDocument();
    expect(sheet.getByRole("button", { name: "Show 2 pull requests" })).toBeInTheDocument();
  });

  it("truncates long project labels with title and reserves non-shrinking count space in the Project menu (UX-268)", async () => {
    const user = userEvent.setup();
    const longName = "extremely-long-monorepo-workspace-name-for-reviews";
    render(
      <PullsToolbar
        openCount={14}
        draftCount={0}
        loading={false}
        filters={{ ...noFilters }}
        onFilters={vi.fn()}
        sort={defaultSort}
        onSort={vi.fn()}
        text=""
        onText={vi.fn()}
        tokens={[]}
        onTokens={vi.fn()}
        onSubmit={vi.fn()}
        projects={[{ id: "p-long", name: longName, color: "blue", count: 14 }]}
        allCount={14}
        authors={[]}
        labels={[]}
        shown={14}
        phone={false}
        oneRepo={false}
        has={pullData}
      />,
    );
    await user.click(screen.getByRole("button", { name: "All projects" }));
    const menu = within(screen.getByRole("menu", { name: "Project" }));
    const item = menu.getByRole("menuitemradio", { name: new RegExp(longName) });
    expect(item).toHaveAttribute("title", longName);
    expect(item.querySelector(".pulls-mi-label")).toHaveTextContent(longName);
    expect(item.querySelector(".pulls-k")).toHaveTextContent("14");

    const css = readFileSync(join(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");
    expect(css).toMatch(/\.pulls-mi-label\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;/s);
    expect(css).toMatch(/\.pulls-k\s*\{[^}]*flex:\s*none;/s);
    expect(css).toMatch(/\.pulls-dot\s*\{[^}]*flex:\s*none;/s);
  });
});
