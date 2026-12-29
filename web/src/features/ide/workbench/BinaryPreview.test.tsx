import { useState } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Document } from "../session/codeSession";
import { IdePreviewToggle } from "./BinaryPreview";

const markdownDoc: Document = {
  file: {
    path: "README.md",
    content: "# Hello\n",
    size: 8,
    binary: false,
    truncated: false,
    revision: "rev-1",
    max_bytes: 1024 * 1024,
    read_only: false,
  },
  text: "# Hello\n",
  pinned: true,
};

function Harness() {
  const [active, setActive] = useState(false);
  return <IdePreviewToggle doc={markdownDoc} active={active} onToggle={() => setActive((prev) => !prev)} />;
}

describe("IdePreviewToggle", () => {
  it("supports roving tabIndex and keyboard switching across Arrow, Home and End keys", async () => {
    const user = userEvent.setup();
    render(<Harness />);

    const code = screen.getByRole("radio", { name: "Code" });
    const preview = screen.getByRole("radio", { name: "Preview" });

    expect(code).toHaveAttribute("aria-checked", "true");
    expect(code).toHaveAttribute("tabindex", "0");
    expect(preview).toHaveAttribute("aria-checked", "false");
    expect(preview).toHaveAttribute("tabindex", "-1");

    code.focus();
    await user.keyboard("{ArrowRight}");
    expect(preview).toHaveFocus();
    expect(preview).toHaveAttribute("aria-checked", "true");
    expect(preview).toHaveAttribute("tabindex", "0");
    expect(code).toHaveAttribute("tabindex", "-1");

    await user.keyboard("{ArrowUp}");
    expect(code).toHaveFocus();
    expect(code).toHaveAttribute("aria-checked", "true");
    expect(code).toHaveAttribute("tabindex", "0");

    await user.keyboard("{End}");
    expect(preview).toHaveFocus();
    expect(preview).toHaveAttribute("aria-checked", "true");

    await user.keyboard("{Home}");
    expect(code).toHaveFocus();
    expect(code).toHaveAttribute("aria-checked", "true");
  });
});
