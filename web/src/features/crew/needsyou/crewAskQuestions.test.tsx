import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { SharedNeedsContext } from "../sharedNeeds";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { useNeedsYou } from "./useNeedsYou";

let mock: MockApi;
const QID = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
}, 60_000);

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

const answerPosts = () =>
  vi
    .mocked(fetch)
    .mock.calls.filter(([url, init]) => String(url) === "/api/crew/needs-you/answer" && init?.method === "POST");

function observedPanel(start: number) {
  let width = start;
  const callbacks = new Set<() => void>();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private readonly targets = new Set<Element>();
      constructor(private readonly send: ResizeObserverCallback) {}
      private emit = () => {
        const entries = Array.from(this.targets, (target) => ({ target, contentRect: { width } } as unknown as ResizeObserverEntry));
        if (entries.length) this.send(entries, this as unknown as ResizeObserver);
      };
      observe(target: Element) {
        this.targets.add(target);
        callbacks.add(this.emit);
        this.emit();
      }
      unobserve(target: Element) {
        this.targets.delete(target);
      }
      disconnect() {
        this.targets.clear();
        callbacks.delete(this.emit);
      }
    },
  );
  return (next: number) => act(() => {
    width = next;
    for (const emit of [...callbacks]) emit();
  });
}

function panelWidth(width: number) {
  observedPanel(width);
}

async function openCrewAsk() {
  mock.reset("crew-inbox-crew-ask");
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).getAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "questions");
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row };
}

describe("crew_ask worker question inbox row", () => {
  it("renders friendly worker role, question text, inline reply input, and Submit button disabled when blank", async () => {
    const { user, row } = await openCrewAsk();
    expect(row).toHaveTextContent("Builder");
    expect(row).not.toHaveTextContent("worker-3cda9f10");
    expect(row).toHaveTextContent("Tighten the redirect allow-list");
    expect(row).toHaveTextContent("Which redirect allow-list should the callback accept?");

    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });
    expect(input).toHaveValue("");
    expect(submit).toBeDisabled();

    await user.type(input, "   ");
    expect(submit).toBeDisabled();

    await user.type(input, "Same-origin paths only.");
    expect(submit).toBeEnabled();
  });

  it("submits the reply to POST /api/crew/needs-you/answer and clears the row on success", async () => {
    const { user, row } = await openCrewAsk();
    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });

    await user.type(input, "  Only same-origin paths.  ");
    await user.click(submit);

    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
    const posts = answerPosts();
    expect(posts).toHaveLength(1);
    expect(JSON.parse(String(posts[0]![1]?.body))).toEqual({
      question_id: QID,
      answer: "Only same-origin paths.",
    });
  });

  it("shows an error alert and preserves the typed reply when submission fails", async () => {
    const { user, row } = await openCrewAsk();
    mock.fail("/api/crew/needs-you/answer", 1, 400, "invalid_input", "Your reply contains something that looks like a secret.", "POST");

    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });

    await user.type(input, "Use safe fallback");
    await user.click(submit);

    const alert = await within(row).findByRole("alert");
    expect(alert).toHaveTextContent("Your reply contains something that looks like a secret.");
    expect(input).toHaveValue("Use safe fallback");
    expect(submit).toBeEnabled();

    // Retry succeeds and clears the row.
    await user.click(submit);
    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
  });

  it("works in narrow panel card mode (NeedsCard)", async () => {
    panelWidth(320);
    const { user, row } = await openCrewAsk();
    expect(row.classList.contains("ny-card")).toBe(true);
    expect(row).toHaveTextContent("Builder");
    expect(row).not.toHaveTextContent("worker-3cda9f10");
    expect(row).toHaveTextContent("Which redirect allow-list should the callback accept?");

    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });
    await user.type(input, "Allow /callback only");
    await user.click(submit);

    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
    expect(answerPosts()).toHaveLength(1);
  });

  it("disables inline reply input and Submit when viewing remotely", async () => {
    useConnection.setState({ remote: true });
    const { row } = await openCrewAsk();
    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });
    expect(input).toBeDisabled();
    expect(submit).toBeDisabled();
  });
});

it("keeps a reply while disconnected and sends nothing until reconnect", async () => {
  const { user, row } = await openCrewAsk();
  const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
  const submit = within(row).getByRole("button", { name: "Submit" });
  await user.type(input, "Keep this draft.");
  try {
    act(() => useConnection.setState({ offline: true }));
    expect(submit).toBeDisabled();
    expect(input).toHaveValue("Keep this draft.");
    expect(answerPosts()).toHaveLength(0);
  } finally {
    act(() => useConnection.setState({ offline: false }));
  }
  expect(submit).toBeEnabled();
});

describe("crew_ask reply draft continuity across width transitions", () => {
  for (const [start, end] of [[479, 480], [480, 479], [479, 390], [480, 620]] as const) {
    for (const leave of [false, true]) {
      it(`retains unsent reply across ${start} -> ${end} -> ${start} (outside focus: ${leave})`, async () => {
        const resize = observedPanel(start);
        const { user } = await openCrewAsk();
        render(<button type="button">Outside inbox</button>);
        const answer = () => screen.getByRole<HTMLInputElement>("textbox", { name: /Answer Chief of Staff about Builder/i });
        const mode = (width: number) => waitFor(() => expect(answer().closest("li")?.classList.contains("ny-card")).toBe(width < 480));
        await mode(start);

        const draft = "Keep the unsent answer.";
        await user.type(answer(), draft);
        expect(answer()).toHaveFocus();
        expect(answer()).toHaveValue(draft);

        const outside = screen.getByRole("button", { name: "Outside inbox" });
        if (leave) await user.click(outside);

        resize(end);
        await mode(end);
        expect(answer()).toHaveValue(draft);
        expect(leave ? outside : answer()).toHaveFocus();
        if (!leave) {
          expect(answer().selectionStart).toBe(draft.length);
          expect(answer().selectionEnd).toBe(draft.length);
        }

        resize(start);
        await mode(start);
        expect(answer()).toHaveValue(draft);
        expect(leave ? outside : answer()).toHaveFocus();
        expect(answerPosts()).toEqual([]);
      });
    }
  }

  it("preserves caret selection when editing across 479 <-> 480 transitions", async () => {
    const resize = observedPanel(479);
    const { user } = await openCrewAsk();
    const answer = () => screen.getByRole<HTMLInputElement>("textbox", { name: /Answer Chief of Staff about Builder/i });
    const mode = (width: number) => waitFor(() => expect(answer().closest("li")?.classList.contains("ny-card")).toBe(width < 480));
    await mode(479);

    await user.type(answer(), "Keep answer");
    answer().setSelectionRange(4, 4);

    resize(480);
    await mode(480);
    expect(answer()).toHaveFocus();
    expect(answer().selectionStart).toBe(4);
    expect(answer().selectionEnd).toBe(4);

    await user.keyboard("!");
    expect(answer()).toHaveValue("Keep! answer");

    resize(479);
    await mode(479);
    expect(answer()).toHaveValue("Keep! answer");
    expect(answer()).toHaveFocus();
    expect(answerPosts()).toEqual([]);
  });

  it("preserves draft after a rejected submit and offline resize, then clears on acceptance", async () => {
    const resize = observedPanel(480);
    const { user } = await openCrewAsk();
    mock.fail("/api/crew/needs-you/answer", 1, 400, "invalid_input", "Rejected reply.", "POST");
    const answer = () => screen.getByRole<HTMLInputElement>("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = () => screen.getByRole("button", { name: "Submit" });
    const mode = (width: number) => waitFor(() => expect(answer().closest("li")?.classList.contains("ny-card")).toBe(width < 480));

    await user.type(answer(), "Retry this draft");
    await user.click(submit());
    expect(await screen.findByRole("alert")).toHaveTextContent("Rejected reply.");

    resize(479);
    await mode(479);
    expect(answer()).toHaveValue("Retry this draft");
    expect(screen.getByRole("alert")).toHaveTextContent("Rejected reply.");

    try {
      act(() => useConnection.setState({ offline: true }));
      resize(480);
      await mode(480);
      expect(answer()).toHaveValue("Retry this draft");
      expect(submit()).toBeDisabled();
    } finally {
      act(() => useConnection.setState({ offline: false }));
    }

    await user.click(submit());
    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
    expect(answerPosts()).toHaveLength(2);
  });

  it("isolates drafts per ask ID across resizes and clears only the accepted ask", async () => {
    const resize = observedPanel(480);
    mock.reset("crew-inbox-crew-ask");
    const onAnswer = vi.fn().mockResolvedValue(true);

    function TwoQuestionsInbox() {
      const state = useNeedsYou(null);
      if (state.status !== "ready") return null;
      const base = state.items[0]!;
      const items = [
        { ...base, id: "question:t-1:q-1", questionId: "q-1", project: "p-one", workerRole: "Builder", from: "Builder" },
        { ...base, id: "question:t-2:q-2", questionId: "q-2", project: "p-two", workerRole: "Reviewer", from: "Reviewer" },
      ];
      return (
        <SharedNeedsContext.Provider value={{ project: null, inboxProject: null, state: { ...state, items, answer: onAnswer }, setRequestId: vi.fn() }}>
          <NeedsYouInbox />
        </SharedNeedsContext.Provider>
      );
    }

    const user = userEvent.setup();
    render(<TwoQuestionsInbox />);
    const first = () => screen.getByRole<HTMLInputElement>("textbox", { name: /Answer Chief of Staff about Builder/i });
    const second = () => screen.getByRole<HTMLInputElement>("textbox", { name: /Answer Chief of Staff about Reviewer/i });
    await waitFor(() => expect(first()).toBeVisible());

    await user.type(first(), "Draft one");
    await user.type(second(), "Draft two");

    resize(479);
    await waitFor(() => expect(first().closest("li")?.classList.contains("ny-card")).toBe(true));
    expect(first()).toHaveValue("Draft one");
    expect(second()).toHaveValue("Draft two");

    resize(480);
    await waitFor(() => expect(first().closest("li")?.classList.contains("ny-item")).toBe(true));
    expect(first()).toHaveValue("Draft one");
    expect(second()).toHaveValue("Draft two");

    const firstRow = first().closest("li")!;
    await user.click(within(firstRow).getByRole("button", { name: "Submit" }));
    await waitFor(() => expect(onAnswer).toHaveBeenCalledWith("q-1", "Draft one"));
    await waitFor(() => expect(first()).toHaveValue(""));
    expect(second()).toHaveValue("Draft two");
  });

  it("keeps focus on a targeted requestId row during initial narrow measurement and resize", async () => {
    const resize = observedPanel(480);
    mock.reset("crew-inbox-crew-ask");
    render(<NeedsYouInbox requestId={`question:task-crew-ask:${QID}`} />);
    const list = await screen.findByRole("list", { name: "Needs you" });
    const row = () => within(list).getAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "questions");
    await waitFor(() => {
      const found = row();
      expect(found).toBeDefined();
      expect(found!.classList.contains("ny-item")).toBe(true);
    });
    expect(row()!).toHaveFocus();
    expect(row()!).toHaveAttribute("data-focus-kept", "true");

    resize(320);
    await waitFor(() => expect(row()?.classList.contains("ny-card")).toBe(true));
    expect(row()!).toHaveFocus();
    expect(row()!).toHaveAttribute("data-focus-kept", "true");
  });

  it("focuses a targeted requestId row when mounted directly at narrow width", async () => {
    observedPanel(320);
    mock.reset("crew-inbox-crew-ask");
    render(<NeedsYouInbox requestId={`question:task-crew-ask:${QID}`} />);
    const list = await screen.findByRole("list", { name: "Needs you" });
    const row = await waitFor(() => {
      const found = within(list).getAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "questions");
      expect(found).toBeDefined();
      expect(found!.classList.contains("ny-card")).toBe(true);
      return found!;
    });
    expect(row).toHaveFocus();
    expect(row).toHaveAttribute("data-focus-kept", "true");
  });
});
