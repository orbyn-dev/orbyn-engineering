import { EditorState, type ChangeSpec } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import {
  applyLineEndingChanges,
  createLineEndingState,
  detectDefaultBreak,
  normalizeLineBreaks,
  type LineBreak,
  type LineEndingState,
} from "./lineEndings";

function reconstruct(state: EditorState, breaks: readonly LineBreak[]): string {
  const doc = state.doc;
  expect(breaks.length).toBe(doc.lines - 1);
  let out = doc.line(1).text;
  for (let i = 2; i <= doc.lines; i += 1) {
    out += breaks[i - 2]! + doc.line(i).text;
  }
  return out;
}

function edit(
  editor: EditorState,
  eol: LineEndingState,
  changes: ChangeSpec,
): { editor: EditorState; eol: LineEndingState } {
  const tr = editor.update({ changes });
  const nextEol = applyLineEndingChanges(eol, { changes: tr.changes, startState: editor });
  expect(nextEol.breaks.length).toBe(tr.state.doc.lines - 1);
  expect(nextEol.text).toBe(reconstruct(tr.state, nextEol.breaks));
  expect(nextEol.crlfCount).toBe(nextEol.breaks.filter(sep => sep === "\r\n").length);
  return { editor: tr.state, eol: nextEol };
}

describe("lineEndings", () => {
  it("detects dominant / first-tie EOL cleanly", () => {
    expect(detectDefaultBreak([])).toBe("\n");
    expect(detectDefaultBreak(["\n", "\n"])).toBe("\n");
    expect(detectDefaultBreak(["\r\n", "\r\n"])).toBe("\r\n");
    expect(detectDefaultBreak(["\r", "\r"])).toBe("\r");
    expect(detectDefaultBreak(["\r\n", "\r\n", "\n"])).toBe("\r\n");
    expect(detectDefaultBreak(["\n", "\n", "\r\n"])).toBe("\n");
    expect(detectDefaultBreak(["\r\n", "\n"])).toBe("\r\n");
    expect(detectDefaultBreak(["\n", "\r\n"])).toBe("\n");
  });

  it("handles pure LF edits, multiline inserts, and deletes", () => {
    const initial = "alpha\nbeta\ngamma\n";
    let state = EditorState.create({ doc: initial });
    let eol = createLineEndingState(initial);
    expect(eol.defaultBreak).toBe("\n");

    ({ editor: state, eol } = edit(state, eol, { from: 6, to: 10, insert: "BETA\nMID" }));
    expect(eol.text).toBe("alpha\nBETA\nMID\ngamma\n");

    ({ eol } = edit(state, eol, { from: 5, to: 11, insert: "-" }));
    expect(eol.text).toBe("alpha-MID\ngamma\n");
  });

  it("handles pure CRLF edits and inserts CRLF for new lines", () => {
    const initial = "one\r\ntwo\r\nthree\r\n";
    let state = EditorState.create({ doc: initial });
    let eol = createLineEndingState(initial);
    expect(eol.defaultBreak).toBe("\r\n");
    expect(state.doc.lines).toBe(4);

    // Edit middle line
    const line2 = state.doc.line(2);
    ({ editor: state, eol } = edit(state, eol, { from: line2.from, to: line2.to, insert: "TWO\nTWO_B" }));
    expect(eol.text).toBe("one\r\nTWO\r\nTWO_B\r\nthree\r\n");

    // Delete line break between TWO and TWO_B
    const breakPos = state.doc.line(2).to;
    ({ eol } = edit(state, eol, { from: breakPos, to: breakPos + 1, insert: "" }));
    expect(eol.text).toBe("one\r\nTWOTWO_B\r\nthree\r\n");
  });

  it("handles pure CR-only files without collapsing lines", () => {
    const initial = "first\rsecond\rthird";
    const state = EditorState.create({ doc: initial });
    let eol = createLineEndingState(initial);
    expect(state.doc.lines).toBe(3);
    expect(eol.defaultBreak).toBe("\r");
    expect(eol.breaks).toEqual(["\r", "\r"]);

    const line2 = state.doc.line(2);
    ({ eol } = edit(state, eol, { from: line2.to, to: line2.to, insert: "\ninserted" }));
    expect(eol.text).toBe("first\rsecond\rinserted\rthird");
  });

  it("edits mixed LF + CRLF + CR files before and after every line without offset corruption", () => {
    // Regression for IDE-010 / IDE-047: bare LF lines before CRLF lines used to shift offsets by +1 per LF line.
    const initial = "lf1\nlf2\ncrlf3\r\nlf4\ncr5\rcrlf6\r\nend";
    let state = EditorState.create({ doc: initial });
    let eol = createLineEndingState(initial);
    expect(state.doc.lines).toBe(7);
    expect(eol.breaks).toEqual(["\n", "\n", "\r\n", "\n", "\r", "\r\n"]);
    expect(eol.defaultBreak).toBe("\n");

    // Edit line 1 (before any CRLF)
    ({ editor: state, eol } = edit(state, eol, { from: 0, to: 3, insert: "LF1!" }));
    expect(eol.text).toBe("LF1!\nlf2\ncrlf3\r\nlf4\ncr5\rcrlf6\r\nend");

    // Edit line 4 (after 2 LF lines and 1 CRLF line)
    const line4 = state.doc.line(4);
    ({ editor: state, eol } = edit(state, eol, { from: line4.from, to: line4.to, insert: "FOUR" }));
    expect(eol.text).toBe("LF1!\nlf2\ncrlf3\r\nFOUR\ncr5\rcrlf6\r\nend");

    // Edit line 6 (after 3 LF, 1 CRLF, 1 CR)
    const line6 = state.doc.line(6);
    ({ editor: state, eol } = edit(state, eol, { from: line6.from + 4, to: line6.to, insert: "SIX" }));
    expect(eol.text).toBe("LF1!\nlf2\ncrlf3\r\nFOUR\ncr5\rcrlfSIX\r\nend");

    // Edit final line
    const line7 = state.doc.line(7);
    ({ eol } = edit(state, eol, { from: line7.from, to: line7.to, insert: "DONE" }));
    expect(eol.text).toBe("LF1!\nlf2\ncrlf3\r\nFOUR\ncr5\rcrlfSIX\r\nDONE");
  });

  it("handles multi-line insert, delete across mixed endings, and simultaneous multi-range edits", () => {
    const initial = "a\r\nb\nc\r\nd\re";
    let state = EditorState.create({ doc: initial });
    let eol = createLineEndingState(initial);
    expect(eol.defaultBreak).toBe("\r\n");

    // Multi-range edit in one ChangeSet: modify line 1, join lines 2-3, and insert newline in line 5
    const l1 = state.doc.line(1);
    const l2 = state.doc.line(2);
    const l3 = state.doc.line(3);
    const l5 = state.doc.line(5);
    ({ editor: state, eol } = edit(state, eol, [
      { from: l1.from, to: l1.to, insert: "A" },
      { from: l2.to, to: l3.from, insert: "+" },
      { from: l5.from, to: l5.to, insert: "E1\nE2" },
    ]));
    expect(eol.text).toBe("A\r\nb+c\r\nd\rE1\r\nE2");

    // Delete across CRLF + CR in one span
    const spanFrom = state.doc.line(2).from + 1;
    const spanTo = state.doc.line(4).from + 1;
    ({ eol } = edit(state, eol, { from: spanFrom, to: spanTo, insert: "X\nY" }));
    expect(eol.text).toBe("A\r\nbX\r\nY1\r\nE2");
  });

  it("matches CodeMirror DefaultSplit on tricky sequences like \\r\\r\\n and empty lines", () => {
    for (const sample of ["", "\n", "\r", "\r\n", "\r\r\n", "\n\r", "a\r\r\nb\r\n\nc\r"]) {
      const state = EditorState.create({ doc: sample });
      const eol = createLineEndingState(sample);
      expect(eol.text).toBe(reconstruct(state, eol.breaks));
      expect(normalizeLineBreaks(sample)).toBe(state.doc.toString());
    }
  });

  it("re-detects defaultBreak cleanly on external LF <-> CRLF reloads", () => {
    const lf = createLineEndingState("hello\nworld\n");
    expect(lf.defaultBreak).toBe("\n");
    expect(normalizeLineBreaks(lf.text)).toBe("hello\nworld\n");

    const crlf = createLineEndingState("hello\r\nworld\r\n");
    expect(crlf.defaultBreak).toBe("\r\n");
    expect(normalizeLineBreaks(crlf.text)).toBe("hello\nworld\n");

    // Editing after reload uses the reloaded file's EOL
    const state = EditorState.create({ doc: crlf.text });
    const afterCrlf = edit(state, crlf, { from: 5, to: 5, insert: "\nmid" });
    expect(afterCrlf.eol.text).toBe("hello\r\nmid\r\nworld\r\n");

    const backToLf = createLineEndingState("hello\nmid\nworld\n");
    expect(backToLf.defaultBreak).toBe("\n");
    const afterLf = edit(EditorState.create({ doc: backToLf.text }), backToLf, { from: 5, to: 5, insert: "\nmore" });
    expect(afterLf.eol.text).toBe("hello\nmore\nmid\nworld\n");
  });

  it("preserves exact byte-for-byte invariants across randomized mixed-EOL edits", () => {
    let seed = 0x4726_1de;
    const rand = (max: number) => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed % max;
    };

    let state = EditorState.create({ doc: "aa\r\nbb\ncc\rdd\r\nee\n\r\nff" });
    let eol = createLineEndingState("aa\r\nbb\ncc\rdd\r\nee\n\r\nff");
    const snippets = ["", "x", "hello", "\n", "p\nq", "1\n2\n3", "  "];

    for (let step = 0; step < 150; step += 1) {
      const len = state.doc.length;
      const a = rand(len + 1);
      const b = rand(len + 1);
      const from = Math.min(a, b);
      const to = Math.max(a, b);
      const insert = snippets[rand(snippets.length)]!;
      ({ editor: state, eol } = edit(state, eol, { from, to, insert }));
    }
    expect(eol.text.length).toBeGreaterThanOrEqual(0);
  });
});
