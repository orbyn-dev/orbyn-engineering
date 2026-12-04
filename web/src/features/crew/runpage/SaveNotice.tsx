import { useState } from "react";
import { Button } from "../../../ui/controls";
import type { SaveFailure } from "./hostSave";

/** The notice's words for a failed save, with the shell's own reason when it gave one. Nothing was written in any case. */
export function failureText(failure: SaveFailure | null): string {
  const lead = "Couldn’t save the file. Nothing was written.";
  const sentence = (text: string) => (/[.!?]$/.test(text) ? text : `${text}.`);
  const reason = failure?.reason ? sentence(`The system said: ${failure.reason}`) : "";
  switch (failure?.code) {
    case "write_failed":
      return `${lead} ${reason || "The system couldn’t write there."} Choose another place, or copy the PR comment instead.`;
    case "too_large":
      return `${lead} This page is too large to save (more than 8 MB). Turn off some sections, or copy the PR comment instead.`;
    case "forbidden":
      return `${lead} Only the main Orbyn window can save files. Copy the PR comment instead.`;
    case "unavailable":
      return `${lead} The file dialog didn’t open. Try again, or copy the PR comment instead.`;
    default:
      return `${lead} Try again, or copy the PR comment instead.`;
  }
}

const when = (at: Date): string =>
  new Intl.DateTimeFormat("en-GB", { weekday: "short", day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit", hour12: false })
    .format(at).replace(",", "").replace(/(\d{4}) /, "$1, ");

/** Frame `runpage-publish-error`: what happened in plain words, that nothing was written, the system's reason and a way forward. */
export function SaveError({ failure, onChooseAnother, onChooseSections, onCopyError }: {
  failure: SaveFailure | null;
  onChooseAnother(): void;
  onChooseSections(): void;
  onCopyError(text: string): void;
}) {
  const text = failureText(failure);
  return (
    <div className="rp-saveerr" role="alert">
      <p>{text}</p>
      <div className="rp-saveerr-acts">
        <Button small onClick={() => onCopyError(text)}>Copy the error</Button>
        {failure?.code === "too_large" ? <Button small onClick={onChooseSections}>Choose what to save</Button> : null}
        {failure?.code === "forbidden" ? null : failure?.code === "too_large" ? null : <Button small onClick={onChooseAnother}>Choose another place</Button>}
      </div>
    </div>
  );
}

/** Frame `runpage-published`: where the file went. The path lives in this component's props only: it is never sent, stored
 * or written into the PR comment. Nothing was uploaded and the saved file stays as it was until the person saves again. */
export function SavedNotice({ path, at, note, onCopyPath }: { path: string; at: Date; note: string | null; onCopyPath(path: string): Promise<boolean> }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="rp-saved" role="status">
      <p>
        Saved on {when(at)} to the place you chose in the file dialog: <code>{path}</code>. It is one static page; open it in a browser or attach it wherever you like.
      </p>
      <div className="rp-saveerr-acts">
        <Button small onClick={() => void onCopyPath(path).then(setCopied)}>Copy the path</Button>
        {copied ? <span className="rp-muted">Path copied.</span> : null}
      </div>
      {note ? <p className="rp-muted">{note}</p> : null}
    </div>
  );
}
