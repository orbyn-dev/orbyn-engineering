import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { RequestChangesCard } from "../RequestChanges";
import { PullHost } from "../pullHost";
import { makePullDetail } from "../support/fakePullsServer";

function OwnPullHarness({ onCancel }: { onCancel(): void }) {
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  return (
    <PullHost.Provider value={makePullDetail({}, { head_sha: "abc1234" })}>
      <button type="button" onClick={() => setOpen(true)}>Request changes</button>
      {open ? (
        <RequestChangesCard
          review={{ head: "abc1234", reject: () => false }}
          projectId="p"
          number={142}
          own
          ownKnown
          note={note}
          onNote={setNote}
          forge="GitHub"
          onCancel={() => { setOpen(false); onCancel(); }}
          onDone={vi.fn()}
          onUnknown={vi.fn()}
        />
      ) : null}
    </PullHost.Provider>
  );
}

describe("RequestChangesCard self-review restriction", () => {
  it("renders the restriction above the textarea, moves focus and scrolls it into view, and returns focus on Escape", () => {
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;
    const onCancel = vi.fn();
    render(<OwnPullHarness onCancel={onCancel} />);

    const trigger = screen.getByRole("button", { name: "Request changes" });
    trigger.focus();
    fireEvent.click(trigger);

    const notice = screen.getByText("You can’t review your own pull request.");
    const textarea = screen.getByRole("textbox", { name: "What needs to change?" });
    expect(notice.compareDocumentPosition(textarea) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(notice).toHaveFocus();
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(textarea).toBeDisabled();
    expect(textarea).toHaveAttribute("aria-describedby", notice.id);
    expect(screen.getAllByRole("button", { name: "Request changes" })[1]).toBeDisabled();

    fireEvent.keyDown(notice, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(trigger).toHaveFocus();
  });
});
