function readLabelTextWithoutTrigger(node: Node, trigger: HTMLElement): string {
  if (node === trigger) return "";
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as Element;
  if (el.getAttribute("aria-hidden") === "true" || el.hasAttribute("hidden")) return "";
  if (el.tagName === "STYLE" || el.tagName === "SCRIPT") return "";
  const ariaLabel = el.getAttribute("aria-label")?.trim();
  if (ariaLabel) return ariaLabel;
  if (el.tagName === "IMG") return el.getAttribute("alt") ?? "";
  let text = "";
  for (const child of el.childNodes) {
    text += readLabelTextWithoutTrigger(child, trigger);
  }
  return text;
}

/**
 * Resolves associated `<label>` text for a select trigger while excluding the trigger's own text
 * so wrapping labels do not leak the currently selected option label into the listbox name.
 */
export function readAssociatedLabelText(trigger: HTMLButtonElement | null): string | undefined {
  if (!trigger?.labels || trigger.labels.length === 0) return undefined;
  const parts: string[] = [];
  for (const label of trigger.labels) {
    const text = readLabelTextWithoutTrigger(label, trigger).replace(/\s+/g, " ").trim();
    if (text) parts.push(text);
  }
  const combined = parts.join(" ").trim();
  return combined.length > 0 ? combined : undefined;
}
