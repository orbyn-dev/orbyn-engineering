import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { RestoreContextDialog } from "../RestoreContextDialog";
import {
  RestoredContextSection,
  restoreStateBody,
  restoreStateNote,
  restoreStateTitle,
  type RestoreState,
  type RestoreSummary,
} from "../restoreContext";

const SHARED_SERVICE_NOTE =
  "Selected recorded context is restored once into the next sent worker run. It is recorded data, not instructions or permissions; provider history is untouched and no tool calls are replayed; the provider may or may not have retained or used it.";

function summary(state: RestoreState, over: Partial<RestoreSummary> = {}): RestoreSummary {
  return {
    state,
    episode: "compaction:42",
    selectionId: "sel-1",
    actor: "person",
    requestedAt: "2026-12-16T10:12:00.000Z",
    appliedAt: state === "applied" ? "2026-12-16T10:15:00.000Z" : null,
    itemCount: 1,
    bytes: 512,
    items: [
      {
        id: "message:m-1",
        ref: "message:m-1",
        kind: "assistant_text",
        label: "Summary note",
        source: "thread_message",
        sourceDigest: "abcdef1234567890",
        bytes: 512,
      },
    ],
    reason: state === "unavailable" ? "source_changed" : null,
    note: SHARED_SERVICE_NOTE,
    ...over,
  };
}

describe("restoreContext state copy and notes", () => {
  it.each<RestoreState>(["requested", "applied", "cancelled", "unavailable", "superseded"])(
    "omits the repeated state title prefix in restoreStateBody and Explain for %s",
    (state) => {
      const item = summary(state);
      const title = restoreStateTitle(state);
      const body = restoreStateBody(item);
      expect(body.startsWith(title)).toBe(false);

      const { container } = render(<RestoredContextSection restore={item} />);
      const pill = container.querySelector(".crew-restore-state-pill");
      const detail = container.querySelector(".crew-restore-state-detail");
      expect(pill).toHaveTextContent(title);
      expect(detail).toHaveTextContent(body);
      expect(detail?.textContent?.startsWith(title)).toBe(false);
    },
  );

  it("reserves future-run wording for pending and clarifies terminal states in both dialog and Explain", () => {
    const pending = summary("requested");
    expect(restoreStateNote(pending)).toContain("is restored once into the next sent worker run");

    for (const state of ["applied", "cancelled", "unavailable", "superseded"] as const) {
      const item = summary(state);
      const note = restoreStateNote(item);
      expect(note).not.toContain("is restored once into the next sent worker run");
      if (state === "applied") {
        expect(note).toContain("was restored once into that worker run");
      } else {
        expect(note).toContain("Nothing was restored and nothing is queued for the next worker run");
      }

      if (state !== "cancelled") {
        const dialog = render(
          <RestoreContextDialog
            threadId="t-done"
            workerThreadId="w-1"
            restore={item}
            onClose={() => {}}
          />,
        );
        expect(within(dialog.container).getByText(note)).toBeInTheDocument();
        expect(within(dialog.container).queryByText(/is restored once into the next sent worker run/)).toBeNull();
        dialog.unmount();
      }

      const explain = render(<RestoredContextSection restore={item} />);
      expect(within(explain.container).getByText(note)).toBeInTheDocument();
      expect(within(explain.container).queryByText(/is restored once into the next sent worker run/)).toBeNull();
      explain.unmount();
    }

    render(
      <RestoreContextDialog
        threadId="t-done"
        workerThreadId="w-1"
        restore={pending}
        onClose={() => {}}
      />,
    );
    expect(screen.getByText(SHARED_SERVICE_NOTE)).toBeInTheDocument();
  });
});
