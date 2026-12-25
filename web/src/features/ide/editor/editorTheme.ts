import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { StateEffect, StateField, type Extension } from "@codemirror/state";
import { Decoration, EditorView, type DecorationSet } from "@codemirror/view";
import { tags } from "@lezer/highlight";

export const editorHighlightStyle = HighlightStyle.define([
  { tag: [tags.comment, tags.lineComment, tags.blockComment, tags.docComment], color: "var(--code-comment)", fontStyle: "italic" },
  { tag: [tags.string, tags.docString, tags.character, tags.attributeValue, tags.special(tags.string)], color: "var(--code-string)" },
  { tag: [tags.number, tags.integer, tags.float, tags.bool, tags.null, tags.atom, tags.literal, tags.unit, tags.regexp, tags.escape], color: "var(--code-number)" },
  { tag: [tags.keyword, tags.controlKeyword, tags.moduleKeyword, tags.definitionKeyword, tags.operatorKeyword, tags.modifier], color: "var(--code-keyword)", fontWeight: "600" },
  { tag: [tags.typeName, tags.className, tags.namespace, tags.tagName, tags.standard(tags.tagName), tags.macroName, tags.labelName], color: "var(--code-type)" },
  {
    tag: [
      tags.function(tags.variableName),
      tags.function(tags.propertyName),
      tags.definition(tags.function(tags.variableName)),
      tags.definition(tags.function(tags.propertyName)),
      tags.standard(tags.variableName),
    ],
    color: "var(--code-function)",
  },
  { tag: [tags.propertyName, tags.definition(tags.propertyName), tags.attributeName], color: "var(--code-type)" },
  { tag: [tags.variableName, tags.definition(tags.variableName), tags.local(tags.variableName), tags.special(tags.variableName), tags.self], color: "var(--code-variable)" },
  { tag: [tags.operator, tags.punctuation, tags.bracket, tags.separator, tags.derefOperator, tags.contentSeparator], color: "var(--color-textSoft)" },
  { tag: [tags.meta, tags.processingInstruction, tags.annotation], color: "var(--code-comment)" },
  { tag: tags.inserted, color: "var(--color-green)" },
  { tag: tags.deleted, color: "var(--color-danger)" },
  { tag: tags.changed, color: "var(--color-warnText)" },
  { tag: tags.invalid, color: "var(--color-danger)", textDecoration: "underline wavy" },
  { tag: [tags.url, tags.link], color: "var(--color-blue)", textDecoration: "underline" },
  { tag: tags.heading, color: "var(--code-keyword)", fontWeight: "600" },
  { tag: tags.strong, fontWeight: "600" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
]);

export const syntaxColors = syntaxHighlighting(editorHighlightStyle);

function buildEditorTheme(dark: boolean): Extension {
  const selectionFocused = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 34%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 24%, transparent)";
  const selectionBlurred = dark
    ? "color-mix(in srgb, var(--color-text) 20%, transparent)"
    : "color-mix(in srgb, var(--color-text) 14%, transparent)";
  const searchMatch = dark
    ? "color-mix(in srgb, var(--color-amberSolid) 26%, transparent)"
    : "color-mix(in srgb, var(--color-amberSolid) 28%, transparent)";
  const searchSelected = dark
    ? "color-mix(in srgb, var(--color-amberSolid) 46%, transparent)"
    : "color-mix(in srgb, var(--color-amberSolid) 48%, transparent)";
  const bracketBg = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 26%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 20%, transparent)";
  const bracketRing = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 52%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 45%, transparent)";
  const selectionMatch = dark
    ? "color-mix(in srgb, var(--color-blueSolid) 20%, transparent)"
    : "color-mix(in srgb, var(--color-blueSolid) 14%, transparent)";

  return EditorView.theme({
    "&": { color: "var(--code-text)", backgroundColor: "var(--color-background)" },
    ".cm-content": { caretColor: "var(--color-text)" },
    ".cm-content ::selection": { backgroundColor: selectionFocused },
    ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--color-text)" },
    ".cm-selectionBackground": { backgroundColor: selectionBlurred },
    "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": { backgroundColor: selectionFocused },
    "&.cm-focused .cm-selectionBackground": { backgroundColor: selectionFocused },
    ".cm-selectionMatch": { backgroundColor: selectionMatch, borderRadius: "2px" },
    ".cm-searchMatch": {
      backgroundColor: searchMatch,
      boxShadow: "inset 0 0 0 1px color-mix(in srgb, var(--color-amberSolid) 46%, transparent)",
      borderRadius: "2px",
    },
    ".cm-searchMatch .cm-selectionMatch": { backgroundColor: "transparent" },
    ".cm-searchMatch.cm-searchMatch-selected": {
      backgroundColor: searchSelected,
      boxShadow: "inset 0 0 0 1px var(--color-warn)",
    },
    "&.cm-focused .cm-matchingBracket": {
      backgroundColor: bracketBg,
      outline: `1px solid ${bracketRing}`,
      borderRadius: "2px",
    },
    "&.cm-focused .cm-nonmatchingBracket": {
      backgroundColor: "var(--color-dangerSoft)",
      outline: "1px solid var(--color-dangerBorder)",
      borderRadius: "2px",
    },
    ".cm-activeLine": { backgroundColor: "var(--color-sunken)" },
    ".cm-activeLineGutter": { backgroundColor: "var(--color-sunken)", color: "var(--color-text)" },
    ".cm-gutters": {
      backgroundColor: "var(--color-background)",
      border: "none",
      color: "var(--color-muted)",
      paddingInline: "6px 10px",
    },
    ".cm-foldGutter span": { color: "var(--color-muted)" },
    ".cm-foldPlaceholder": {
      backgroundColor: "var(--color-chip)",
      border: "1px solid var(--color-borderStrong)",
      color: "var(--color-muted)",
      borderRadius: "var(--radius-xs)",
      padding: "0 5px",
      margin: "0 2px",
      cursor: "pointer",
    },
    ".cm-panels": {
      backgroundColor: "var(--surface-popover)",
      color: "var(--color-text)",
      backdropFilter: "blur(18px)",
      WebkitBackdropFilter: "blur(18px)",
      boxShadow: "var(--shadow-popover)",
    },
    ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--color-border)" },
    ".cm-panels.cm-panels-bottom": { borderTop: "1px solid var(--color-border)" },
    ".cm-tooltip": {
      backgroundColor: "var(--surface-popover)",
      color: "var(--color-text)",
      border: "1px solid var(--color-border)",
      borderRadius: "var(--radius-lg)",
      boxShadow: "var(--shadow-popover)",
      backdropFilter: "blur(18px)",
      WebkitBackdropFilter: "blur(18px)",
    },
    ".cm-tooltip-section:not(:first-child)": { borderTop: "1px solid var(--color-border)" },
    ".cm-tooltip .cm-tooltip-arrow:before": { borderTopColor: "var(--color-border)", borderBottomColor: "var(--color-border)" },
    ".cm-tooltip .cm-tooltip-arrow:after": { borderTopColor: "var(--surface-popover)", borderBottomColor: "var(--surface-popover)" },
    ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": {
      backgroundColor: "var(--color-selected)",
      color: "var(--color-selectedText)",
    },
    ".cm-tooltip.cm-tooltip-autocomplete-disabled > ul > li[aria-selected]": {
      backgroundColor: "var(--color-sunken)",
      color: "var(--color-muted)",
    },
    ".cm-specialChar": { color: "var(--color-danger)" },
    ".cm-placeholder": { color: "var(--color-muted)" },
  }, { dark });
}

const lightEditorTheme = buildEditorTheme(false);
const darkEditorTheme = buildEditorTheme(true);
export const isDarkTheme = () => typeof document !== "undefined" && document.documentElement.dataset.theme === "dark";
export const editorThemeFor = (dark: boolean) => (dark ? darkEditorTheme : lightEditorTheme);

export function buildTypographyTheme(codeFont: string, codeSize: number): Extension {
  const fontFamily = codeFont ? `${codeFont}, var(--font-mono)` : "var(--font-mono)";
  const size = Number.isFinite(codeSize) && codeSize >= 9 && codeSize <= 32 ? `${codeSize}px` : "var(--text-small)";
  return EditorView.theme({
    ".cm-scroller": {
      fontFamily,
      fontSize: size,
    },
  });
}

const jumpFlashDecoration = Decoration.line({ class: "cm-jump-flash" });
export const setJumpFlashLine = StateEffect.define<number | null>();

export const jumpFlashField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    let next = value.map(tr.changes);
    for (const effect of tr.effects) {
      if (effect.is(setJumpFlashLine)) {
        if (effect.value === null) {
          next = Decoration.none;
        } else {
          const lineNo = Math.max(1, Math.min(effect.value, tr.state.doc.lines));
          const line = tr.state.doc.line(lineNo);
          next = Decoration.set([jumpFlashDecoration.range(line.from)]);
        }
      }
    }
    return next;
  },
  provide: (field) => EditorView.decorations.from(field),
});
