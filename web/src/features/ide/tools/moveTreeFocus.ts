import type { KeyboardEvent } from "react";

/** Navigate only visible checkout rows, leaving nested inputs and file menus alone. */
export function moveTreeFocus(
  event: KeyboardEvent<HTMLDivElement>,
  onRenameShortcut?: (path: string, directory: boolean) => void,
) {
  const row = event.target;
  if (!(row instanceof HTMLButtonElement) || !row.matches(".code-row[title]") || event.defaultPrevented ||
      event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
  const rows = [...event.currentTarget.querySelectorAll<HTMLButtonElement>(".code-row[title]:enabled")];
  const index = rows.indexOf(row);
  const expanded = row.getAttribute("aria-expanded");
  let next: HTMLButtonElement | undefined;
  switch (event.key) {
    case "F2":
      if (onRenameShortcut && row.title && row.dataset.readonly !== "true") {
        event.preventDefault();
        onRenameShortcut(row.title, expanded !== null);
      }
      return;
    case "ArrowDown": next = rows[index + 1]; break;
    case "ArrowUp": next = rows[index - 1]; break;
    case "Home": next = rows[0]; break;
    case "End": next = rows.at(-1); break;
    case "ArrowRight":
      if (expanded === "false") row.click();
      else if (expanded && rows[index + 1]?.title.startsWith(row.title + "/")) next = rows[index + 1];
      break;
    case "ArrowLeft":
      if (expanded === "true") row.click();
      else next = rows.find((item) => item.title === row.title.split("/").slice(0, -1).join("/"));
      break;
    default: return;
  }
  event.preventDefault();
  next?.focus();
}
