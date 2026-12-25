import { Button } from "../../ui/controls";
// The notice is a plain document the build carries inside the app, so a person reads it
// with no request and the text shown is the file that was reviewed, not a summary of it.
import notice from "./appDataNotice.txt?raw";

/** The document's own text, for the screens that show it and the tests that guard it. */
export const APP_DATA_NOTICE = notice;

/** Readable prose, not code: the pre keeps the document's line breaks and wraps long lines. */
const PANEL = {
  margin: 0,
  whiteSpace: "pre-wrap",
  overflowWrap: "anywhere",
  fontSize: 12,
  lineHeight: 1.55,
} as const;

/** Settings → About owns the open state and renders the notice below this button. */
export function AppDataNoticeButton({ open, onToggle, label = "Read" }: { open: boolean; onToggle(): void; label?: string }) {
  return (
    <Button
      small
      tone="quiet"
      aria-expanded={open}
      aria-label={open ? "Hide the app data notice" : "Read the app data notice"}
      onClick={onToggle}
    >
      {open ? "Hide" : label}
    </Button>
  );
}

/** The notice itself, drawn under the row that opened it. */
export function AppDataNoticePanel() {
  return <pre style={PANEL}>{APP_DATA_NOTICE}</pre>;
}
