import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { useAnswerErrors } from "./answer";
import { setAttentionApi } from "./contract";
import { useAttention } from "./store";
import { TerminalAttention } from "./TerminalAttention";

const ANSWER_URL = "/api/threads/t1/terminals/tm1/answer";
const at = (seq: number, value: unknown) => ({ seq, ts: "2026-11-22T14:12:03Z", thread_id: "t1", event: { type: "CUSTOM", name: "orbyn.terminal_attention", value } });
const waiting = (over: Record<string, unknown> = {}) => ({ v: 1, op: "waiting", id: "a1", terminal_id: "tm1", terminal_title: "dev", engine: "claude", kind: "yes_no", since: new Date(Date.now() - 38_000).toISOString(), excerpt: ["Overwrite auth/redirect.ts with the new version? (y/N)"], ...over });

let mock: MockApi;

/** The body of each answer the mock took, as sent. */
const sent = () => mock.terminals.answered().map((one) => one.body);

function show(value: Record<string, unknown>, listed: unknown[] = [value]) {
  mock.terminals.setWaiting("t1", listed);
  act(() => { useAttention.getState().receive(at(1, value)); });
  render(<TerminalAttention threadId="t1" onOpen={() => undefined} />);
}

beforeEach(() => {
  mock = installMockFetch();
  useAttention.getState().reset();
  useAnswerErrors.getState().reset();
  setAttentionApi({ subscribe: () => () => undefined });
});
afterEach(() => {
  cleanup();
  setAttentionApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("a yes or no question", () => {
  it("draws Yes and No beside Open terminal and Dismiss, and no field", () => {
    show(waiting());
    for (const name of ["Yes", "No", "Open terminal", "Dismiss"]) expect(screen.getByRole("button", { name })).toBeInTheDocument();
    expect(screen.getByText("Sent to the terminal as y or n")).toBeInTheDocument();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: "Answer here" })).toBeNull();
  });
  it("sends {item_id, yes_no} for Yes and for No, and the item closes when the service lists it no more", async () => {
    show(waiting(), []);
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    await waitFor(() => expect(screen.getByText(/Answered in the terminal “dev”/)).toBeInTheDocument());
    expect(sent()).toEqual([{ item_id: "a1", yes_no: "yes" }]);
    expect(mock.terminals.answered()[0]).toMatchObject({ threadId: "t1", terminalId: "tm1" });
    cleanup();
    act(() => { useAttention.getState().receive(at(2, waiting({ id: "a2" }))); });
    render(<TerminalAttention threadId="t1" onOpen={() => undefined} />);
    fireEvent.click(screen.getByRole("button", { name: "No" }));
    await waitFor(() => expect(sent()).toHaveLength(2));
    expect(sent()[1]).toEqual({ item_id: "a2", yes_no: "no" });
  });
  it("sends once for a second press while the first is in flight, and shows the busy state", async () => {
    show(waiting());
    const yes = screen.getByRole("button", { name: "Yes" });
    fireEvent.click(yes);
    fireEvent.click(yes);
    fireEvent.click(screen.getByRole("button", { name: "No" }));
    expect(screen.getByRole("button", { name: "Yes" })).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("button", { name: "No" })).toBeDisabled();
    await waitFor(() => expect(screen.getByRole("button", { name: "Yes" })).not.toHaveAttribute("aria-busy"));
    expect(sent()).toEqual([{ item_id: "a1", yes_no: "yes" }]);
  });
});

describe("a question that takes text", () => {
  const question = () => waiting({ id: "q1", kind: "question", excerpt: ["Which test command should I run to check the fix?"] });
  it("draws Answer here, not Yes or No, and Answer here opens a one-line field with the frame's labels", async () => {
    show(question());
    expect(screen.queryByRole("button", { name: "Yes" })).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    await userEvent.setup().click(screen.getByRole("button", { name: "Answer here" }));
    expect(screen.getByRole("textbox", { name: "Type what you would type in the terminal" })).toBeInTheDocument();
    expect(screen.getByText("Sent to the terminal as typed text, then Enter. It is not a message to the engine, and the thread does not keep it.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send to the terminal" })).toBeDisabled();
    await userEvent.setup().click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(sent()).toEqual([]);
  });
  it("sends {item_id, text} as typed, trailing space kept, with the button and with Enter", async () => {
    const user = userEvent.setup();
    show(question(), []);
    await user.click(screen.getByRole("button", { name: "Answer here" }));
    await user.type(screen.getByRole("textbox"), "npm run test:e2e ");
    await user.click(screen.getByRole("button", { name: "Send to the terminal" }));
    await waitFor(() => expect(sent()).toHaveLength(1));
    expect(sent()[0]).toEqual({ item_id: "q1", text: "npm run test:e2e " });
    expect(Object.keys(sent()[0] as object).sort()).toEqual(["item_id", "text"]);
  });
  it("sends with Enter in the field", async () => {
    const user = userEvent.setup();
    show(question(), []);
    await user.click(screen.getByRole("button", { name: "Answer here" }));
    await user.type(screen.getByRole("textbox"), "yes please{Enter}");
    await waitFor(() => expect(sent()).toEqual([{ item_id: "q1", text: "yes please" }]));
  });
  it("sends nothing for empty or blank text", async () => {
    const user = userEvent.setup();
    show(question());
    await user.click(screen.getByRole("button", { name: "Answer here" }));
    await user.type(screen.getByRole("textbox"), "{Enter}");
    await user.type(screen.getByRole("textbox"), "   {Enter}");
    fireEvent.click(screen.getByRole("button", { name: "Send to the terminal" }));
    expect(sent()).toEqual([]);
    expect(screen.getByRole("button", { name: "Send to the terminal" })).toBeDisabled();
  });
  it("keeps what was typed when the service refuses it, and shows the service's words", async () => {
    const user = userEvent.setup();
    show(question());
    mock.fail(ANSWER_URL, 1, 400, "invalid_input", "That answer is too long.", "POST");
    await user.click(screen.getByRole("button", { name: "Answer here" }));
    await user.type(screen.getByRole("textbox"), "abc");
    await user.click(screen.getByRole("button", { name: "Send to the terminal" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That answer is too long.");
    expect(screen.getByRole("textbox")).toHaveValue("abc");
  });
  describe("checked here before it is sent", () => {
    const typeIn = async (value: string) => {
      show(question());
      await userEvent.setup().click(screen.getByRole("button", { name: "Answer here" }));
      fireEvent.change(screen.getByRole("textbox"), { target: { value } });
      fireEvent.click(screen.getByRole("button", { name: "Send to the terminal" }));
    };
    const kept = (value: string) => {
      expect(screen.getByRole("textbox")).toHaveValue(value);
      expect(screen.getByRole("button", { name: "Send to the terminal" })).toBeEnabled();
    };
    it("refuses more than 4096 bytes with the service's sentence and sends nothing", async () => {
      const value = "a".repeat(4097);
      await typeIn(value);
      expect(await screen.findByRole("alert")).toHaveTextContent("That answer is too long.");
      expect(sent()).toEqual([]);
      kept(value);
    });
    it("counts bytes, not characters: 2100 two-byte letters are refused", async () => {
      const value = "é".repeat(2100);
      expect(value.length).toBeLessThan(4096);
      await typeIn(value);
      expect(await screen.findByRole("alert")).toHaveTextContent("That answer is too long.");
      expect(sent()).toEqual([]);
    });
    it("takes exactly 4096 bytes", async () => {
      show(question(), []);
      await userEvent.setup().click(screen.getByRole("button", { name: "Answer here" }));
      fireEvent.change(screen.getByRole("textbox"), { target: { value: "a".repeat(4096) } });
      fireEvent.click(screen.getByRole("button", { name: "Send to the terminal" }));
      await waitFor(() => expect(sent()).toHaveLength(1));
      expect(screen.queryByRole("alert")).toBeNull();
    });
    it("refuses a tab with the control characters sentence and sends nothing", async () => {
      await typeIn("a\tb");
      expect(await screen.findByRole("alert")).toHaveTextContent("That answer has control characters.");
      expect(sent()).toEqual([]);
      kept("a\tb");
    });
    it("refuses an escape and a delete character too", async () => {
      await typeIn("a\u001b[31m");
      expect(await screen.findByRole("alert")).toHaveTextContent("That answer has control characters.");
      fireEvent.change(screen.getByRole("textbox"), { target: { value: "a\u007f" } });
      fireEvent.click(screen.getByRole("button", { name: "Send to the terminal" }));
      expect(screen.getByRole("alert")).toHaveTextContent("That answer has control characters.");
      expect(sent()).toEqual([]);
    });
    it("makes no request for a refused answer", async () => {
      const calls = vi.fn(globalThis.fetch);
      vi.stubGlobal("fetch", calls);
      await typeIn("a\tb");
      await screen.findByRole("alert");
      expect(calls).not.toHaveBeenCalled();
    });
  });
});

describe("a secret", () => {
  it("has no field, no Answer here, no Yes or No: Open terminal and Dismiss as before", () => {
    show(waiting({ kind: "secret", excerpt: ["Password:"] }));
    expect(screen.queryByRole("textbox")).toBeNull();
    for (const absent of ["Answer here", "Yes", "No"]) expect(screen.queryByRole("button", { name: absent })).toBeNull();
    expect(screen.getByRole("button", { name: "Open terminal" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
    expect(sent()).toEqual([]);
  });
});

describe("a refused answer", () => {
  it.each([
    [400, "invalid_input", "Open the terminal to answer this one."],
    [400, "invalid_input", "This question takes text."],
    [400, "invalid_input", "That answer has control characters."],
    [400, "invalid_input", "Answer with text or yes or no."],
    [404, "not_found", "Not found."],
    [403, "desktop_required", "The desktop app is needed for this."],
    [429, "rate_limited", "Too many answers just now. Wait a minute, or open the terminal."],
  ])("shows the service's words for %i %s next to the item, which stays", async (status, code, message) => {
    show(waiting());
    mock.fail(ANSWER_URL, 1, status, code, message, "POST");
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(message);
    expect(screen.getByRole("button", { name: "Yes" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Open terminal" })).toBeInTheDocument();
  });
  it("clears the words when the person presses again", async () => {
    show(waiting());
    mock.fail(ANSWER_URL, 1, 429, "rate_limited", "Too many answers just now. Wait a minute, or open the terminal.", "POST");
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    await screen.findByRole("alert");
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    await waitFor(() => expect(sent()).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });
  it("reads the list again after 'not waiting any more', closes the item and keeps the words", async () => {
    show(waiting(), []);
    mock.fail(ANSWER_URL, 1, 400, "invalid_input", "That question is not waiting any more.", "POST");
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That question is not waiting any more.");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Yes" })).toBeNull());
    expect(screen.getByText(/continued/)).toBeInTheDocument();
    expect(sent()).toEqual([]);
  });
  it("reads the list again after 404 because the terminal ended, closes the item and keeps the words", async () => {
    show(waiting(), []);
    mock.fail(ANSWER_URL, 1, 404, "not_found", "Not found.", "POST");
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Not found.");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Yes" })).toBeNull());
    expect(sent()).toEqual([]);
  });
  it("does not close the item when the read after the refusal fails too", async () => {
    show(waiting());
    mock.fail(ANSWER_URL, 1, 400, "invalid_input", "That question is not waiting any more.", "POST");
    mock.fail("/api/threads/t1/terminal-attention", 1, 500, "internal", "Something went wrong.", "GET");
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "Yes" })).toBeInTheDocument();
  });
});

describe("SA-PAN-12: inline answer form focus restoration", () => {
  const question = () => waiting({ id: "q-focus", kind: "question", excerpt: ["Which command?"] });

  it("returns focus to Answer here on Cancel and Escape without stealing external focus", async () => {
    const user = userEvent.setup();
    const outside = document.createElement("button");
    outside.textContent = "Outside";
    document.body.append(outside);
    try {
      const parentEsc = vi.fn();
      window.addEventListener("keydown", parentEsc);
      show(question());

      await user.click(screen.getByRole("button", { name: "Answer here" }));
      expect(screen.getByRole("textbox")).toHaveFocus();
      await user.click(screen.getByRole("button", { name: "Cancel" }));
      expect(screen.getByRole("button", { name: "Answer here" })).toHaveFocus();

      await user.click(screen.getByRole("button", { name: "Answer here" }));
      const input = screen.getByRole("textbox");
      expect(input).toHaveFocus();
      fireEvent.keyDown(input, { key: "Escape" });
      expect(screen.getByRole("button", { name: "Answer here" })).toHaveFocus();
      expect(parentEsc).not.toHaveBeenCalled();

      await user.click(screen.getByRole("button", { name: "Answer here" }));
      outside.focus();
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
      expect(outside).toHaveFocus();
      window.removeEventListener("keydown", parentEsc);
    } finally {
      outside.remove();
    }
  });
});

describe("UX-308: yes/no hint layout on narrow cards", () => {
  it("renders the yes/no hint on its own line outside .ta-acts and keeps .ta-acts wrappable in narrow containers", () => {
    show(waiting());
    const hint = screen.getByText("Sent to the terminal as y or n");
    expect(hint.tagName).toBe("P");
    expect(hint.closest(".ta-acts")).toBeNull();
    expect(hint.closest(".ta-item")).not.toBeNull();

    const css = readFileSync(join(process.cwd(), "src/styles/terminalAttention.css"), "utf8");
    const narrowBlock = /@container\s+ta\s*\(max-width:\s*420px\)\s*\{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
    expect(narrowBlock).not.toMatch(/flex-wrap:\s*nowrap/);
    expect(css).toMatch(/\.ta-acts\s*\{[^}]*flex-wrap:\s*wrap/s);
  });
});
