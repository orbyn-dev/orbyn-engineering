import { fireEvent, render, screen } from "@testing-library/react";
import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { describe, expect, it } from "vitest";
import type { Thread } from "../../../../api/types";
import { handleComposerKey, type KeyContext } from "./composerKeys";
import type { RecallPosition } from "./composerInput";
import type { Suggestion } from "./MentionMenu";

const thread = { id: "thread-1" } as Thread;

const suggestions = (...values: string[]): Suggestion[] =>
  values.map((value) => ({ value, detail: null }));

interface HarnessProps {
  initial?: string;
  sendShortcut?: KeyContext["sendShortcut"];
  busy?: boolean;
  history?: string[];
  menuOpen?: boolean;
  matches?: Suggestion[];
  active?: number;
}

/**
 * The composer's text area with the real key handler and the state a key can change:
 * the draft, the menu's highlight, its dismissal, and what Send and Pick were asked for.
 */
function Harness({
  initial = "",
  sendShortcut = "enter",
  busy = false,
  history = [],
  menuOpen = false,
  matches = [],
  active = 0,
}: HarnessProps) {
  const [draft, setDraft] = useState(initial);
  const [highlight, setHighlight] = useState(active);
  const [dismissed, setDismissed] = useState(false);
  const [recall, setRecall] = useState<RecallPosition | null>(null);
  const [sent, setSent] = useState<string[]>([]);
  const [picked, setPicked] = useState<string[]>([]);
  const [shiftPaste, setShiftPaste] = useState(false);
  const shiftPasteRef = useRef(false);
  const caretAfterEdit = useRef<number | null>(null);
  const selectionEndAfterEdit = useRef<number | null>(null);
  const field = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const element = field.current;
    if (!element || caretAfterEdit.current === null) return;
    element.setSelectionRange(caretAfterEdit.current, selectionEndAfterEdit.current ?? caretAfterEdit.current);
    caretAfterEdit.current = null;
    selectionEndAfterEdit.current = null;
  }, [draft]);

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    handleComposerKey(event, {
      thread,
      draft,
      menuOpen: menuOpen && !dismissed,
      matches,
      active: highlight,
      history,
      recall,
      busy,
      sendShortcut,
      shiftPaste: shiftPasteRef,
      caretAfterEdit,
      selectionEndAfterEdit,
      setHighlight,
      setMenuDismissed: setDismissed,
      setRecall,
      setDraft: (_threadId, text) => setDraft(text),
      pick: (suggestion) => {
        setPicked((current) => [...current, suggestion.value]);
        setDraft(suggestion.value);
      },
      send: async (followUp = "default") => {
        setSent((current) => [...current, followUp]);
        return true;
      },
    });
    setShiftPaste(shiftPasteRef.current);
  };

  return (
    <>
      <textarea
        ref={field}
        aria-label="Draft"
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={onKeyDown}
      />
      <p aria-label="Sent">{sent.join(",")}</p>
      <p aria-label="Picked">{picked.join(",")}</p>
      <p aria-label="Highlight">{highlight}</p>
      <p aria-label="Shift paste">{shiftPaste ? "on" : "off"}</p>
      {dismissed ? <p>Menu dismissed</p> : null}
    </>
  );
}

const field = () => screen.getByRole("textbox", { name: "Draft" }) as HTMLTextAreaElement;

const press = (key: string, init: Record<string, unknown> = {}) => {
  const box = field();
  fireEvent.keyDown(box, { key, ...init });
  return box;
};

describe("composer keys: the suggestion menu", () => {
  it("walks the suggestions with the arrows and wraps at both ends", () => {
    render(<Harness menuOpen matches={suggestions("alpha", "beta", "gamma")} />);
    press("ArrowDown");
    expect(screen.getByLabelText("Highlight")).toHaveTextContent("1");
    press("ArrowDown");
    expect(screen.getByLabelText("Highlight")).toHaveTextContent("2");
    press("ArrowDown");
    expect(screen.getByLabelText("Highlight")).toHaveTextContent("0");
    press("ArrowUp");
    expect(screen.getByLabelText("Highlight")).toHaveTextContent("2");
  });

  it("picks the highlighted suggestion with Enter, without sending", () => {
    render(<Harness menuOpen matches={suggestions("alpha", "beta")} active={1} />);
    press("Enter");
    expect(screen.getByLabelText("Picked")).toHaveTextContent("beta");
    expect(field()).toHaveValue("beta");
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });

  it("picks with Tab", () => {
    render(<Harness menuOpen matches={suggestions("alpha", "beta")} />);
    press("Tab");
    expect(screen.getByLabelText("Picked")).toHaveTextContent("alpha");
  });

  it("dismisses the menu on Escape without picking or sending", () => {
    render(<Harness menuOpen matches={suggestions("alpha", "beta")} />);
    press("Escape");
    expect(screen.getByText("Menu dismissed")).toBeVisible();
    expect(screen.getByLabelText("Picked")).toBeEmptyDOMElement();
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });

  it("leaves Shift+Enter in an open menu to the field's own line rule", () => {
    render(<Harness menuOpen matches={suggestions("alpha")} initial="plain" />);
    press("Enter", { shiftKey: true });
    expect(screen.getByLabelText("Picked")).toBeEmptyDOMElement();
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
    expect(field()).toHaveValue("plain");
  });

  it("jumps to the first and last suggestion with Home and End", () => {
    render(<Harness menuOpen matches={suggestions("alpha", "beta", "gamma")} active={1} />);
    press("End");
    expect(screen.getByLabelText("Highlight")).toHaveTextContent("2");
    press("Home");
    expect(screen.getByLabelText("Highlight")).toHaveTextContent("0");
  });

  it("dismisses a loading or no-match suggestion popover on Escape", () => {
    const fieldEl = (() => {
      function EmptyPopover() {
        const [dismissed, setDismissed] = useState(false);
        return (
          <>
            <textarea
              aria-label="Draft"
              value="@none"
              onChange={() => undefined}
              onKeyDown={(event) =>
                handleComposerKey(event, {
                  thread,
                  draft: "@none",
                  menuOpen: false,
                  suggestOpen: !dismissed,
                  matches: [],
                  active: 0,
                  history: [],
                  recall: null,
                  busy: false,
                  sendShortcut: "enter",
                  shiftPaste: { current: false },
                  caretAfterEdit: { current: null },
                  selectionEndAfterEdit: { current: null },
                  setHighlight: () => undefined,
                  setMenuDismissed: setDismissed,
                  setRecall: () => undefined,
                  setDraft: () => undefined,
                  pick: () => undefined,
                  send: async () => true,
                })
              }
            />
            {dismissed ? <p>Empty dismissed</p> : null}
          </>
        );
      }
      render(<EmptyPopover />);
      return screen.getByRole("textbox", { name: "Draft" });
    })();
    fireEvent.keyDown(fieldEl, { key: "Escape" });
    expect(screen.getByText("Empty dismissed")).toBeVisible();
  });
});

describe("composer keys: history", () => {
  it("recalls sent prompts from an empty field and walks back forward again", () => {
    render(<Harness history={["one", "two", "three"]} />);
    const box = field();
    box.focus();
    box.setSelectionRange(0, 0);
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveValue("three");
    box.setSelectionRange(0, 0);
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveValue("two");
    box.setSelectionRange(0, 0);
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveValue("one");
    box.setSelectionRange(3, 3);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box).toHaveValue("two");
    box.setSelectionRange(3, 3);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box).toHaveValue("three");
    box.setSelectionRange(5, 5);
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box).toHaveValue("");
  });

  it("recalls only from the field's edge and only over unedited recalled text", () => {
    render(<Harness history={["one", "two"]} initial="typing" />);
    const box = field();
    box.focus();
    box.setSelectionRange(0, 0);
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveValue("typing");

    // A modified arrow belongs to the engine's own editor shortcuts, not the history.
    fireEvent.keyDown(box, { key: "ArrowUp", metaKey: true });
    expect(box).toHaveValue("typing");

    // Away from the start, the caret keeps its ordinary arrow-key movement.
    box.setSelectionRange(2, 2);
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box).toHaveValue("typing");
  });
});

describe("composer keys: editing", () => {
  it("nests and lifts a code block with Tab and Shift+Tab, keeping a multi-line selection", () => {
    render(<Harness initial={"```ts\none\ntwo\n```"} />);
    const box = field();
    box.focus();
    box.setSelectionRange(7, 12);
    fireEvent.keyDown(box, { key: "Tab" });
    expect(box).toHaveValue("```ts\n  one\n  two\n```");
    expect(box.selectionStart).toBe(9);
    expect(box.selectionEnd).toBe(16);

    fireEvent.keyDown(box, { key: "Tab", shiftKey: true });
    expect(box).toHaveValue("```ts\none\ntwo\n```");
    expect(box.selectionStart).toBe(7);
    expect(box.selectionEnd).toBe(12);
  });

  it("nests a list item with Tab and lifts it with Shift+Tab", () => {
    render(<Harness initial="- one" />);
    const box = field();
    box.focus();
    box.setSelectionRange(5, 5);
    fireEvent.keyDown(box, { key: "Tab" });
    expect(box).toHaveValue("  - one");
    expect(box.selectionStart).toBe(7);
    fireEvent.keyDown(box, { key: "Tab", shiftKey: true });
    expect(box).toHaveValue("- one");
    expect(box.selectionStart).toBe(5);
  });

  it("leaves Tab alone on a line that is not a list or a code block", () => {
    render(<Harness initial="plain text" />);
    const box = field();
    box.focus();
    box.setSelectionRange(5, 5);
    fireEvent.keyDown(box, { key: "Tab" });
    expect(box).toHaveValue("plain text");
    expect(box.selectionStart).toBe(5);
  });

  it("closes a code block from its last empty line and starts outside it", () => {
    render(<Harness initial={"```js\nlet a = 1;\n"} />);
    const box = field();
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box).toHaveValue("```js\nlet a = 1;\n```\n");
    expect(box.selectionStart).toBe(box.value.length);
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });

  it("keeps Enter inside a code block's text as a new line", () => {
    render(<Harness initial={"```js\ncode"} />);
    const box = field();
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box).toHaveValue("```js\ncode\n");
    expect(box.selectionStart).toBe(box.value.length);
  });

  it("continues a list on Shift+Enter", () => {
    render(<Harness initial="- one" />);
    const box = field();
    box.focus();
    box.setSelectionRange(5, 5);
    fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    expect(box).toHaveValue("- one\n- ");
    expect(box.selectionStart).toBe(8);
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });

  it("leaves ordinary Shift+Enter as a plain new line", () => {
    render(<Harness initial="plain" />);
    const plain = field();
    plain.focus();
    plain.setSelectionRange(5, 5);
    fireEvent.keyDown(plain, { key: "Enter", shiftKey: true });
    expect(plain).toHaveValue("plain");
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });

  it("marks Shift+V for the paste handler", () => {
    render(<Harness />);
    press("v", { shiftKey: true });
    expect(screen.getByLabelText("Shift paste")).toHaveTextContent("on");
    press("v");
    expect(screen.getByLabelText("Shift paste")).toHaveTextContent("off");
    press("V", { shiftKey: true });
    expect(screen.getByLabelText("Shift paste")).toHaveTextContent("on");
  });
});

describe("composer keys: sending", () => {
  it("sends on Enter when Enter is the send key", () => {
    render(<Harness initial="hello" />);
    press("Enter");
    expect(screen.getByLabelText("Sent")).toHaveTextContent("default");
  });

  it("asks to send the opposite while busy when Mod+Enter is pressed under the Enter setting", () => {
    render(<Harness initial="hello" busy />);
    press("Enter", { ctrlKey: true });
    expect(screen.getByLabelText("Sent")).toHaveTextContent("opposite");
  });

  it("leaves Alt+Mod+Enter to the shell and does not send", () => {
    render(<Harness initial="hello" />);
    press("Enter", { altKey: true, metaKey: true });
    press("Enter", { altKey: true, ctrlKey: true });
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });

  it("sends a one-line draft on Enter when the setting sends on Enter unless multi-line", () => {
    render(<Harness initial="one line" sendShortcut="mod-enter-multiline" />);
    press("Enter");
    expect(screen.getByLabelText("Sent")).toHaveTextContent("default");
  });

  it("keeps a multi-line draft on Enter under the multi-line setting and sends on Mod+Enter", () => {
    render(<Harness initial={"one\ntwo"} sendShortcut="mod-enter-multiline" />);
    press("Enter");
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
    press("Enter", { ctrlKey: true });
    expect(screen.getByLabelText("Sent")).toHaveTextContent("default");
  });

  it("never sends a plain Enter when the setting is Mod+Enter", () => {
    render(<Harness initial="hello" sendShortcut="mod-enter" />);
    press("Enter");
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
    press("Enter", { metaKey: true });
    expect(screen.getByLabelText("Sent")).toHaveTextContent("default");
  });

  it("asks for the opposite send when busy and Shift+Mod+Enter is pressed, then the default", () => {
    render(<Harness initial="hello" sendShortcut="mod-enter" busy />);
    press("Enter", { ctrlKey: true, shiftKey: true });
    expect(screen.getByLabelText("Sent")).toHaveTextContent("opposite");
    press("Enter", { ctrlKey: true });
    expect(screen.getByLabelText("Sent")).toHaveTextContent("opposite,default");
  });

  it("does nothing while an input method is composing", () => {
    render(<Harness initial="hello" />);
    press("Enter", { isComposing: true });
    expect(screen.getByLabelText("Sent")).toBeEmptyDOMElement();
  });
});
