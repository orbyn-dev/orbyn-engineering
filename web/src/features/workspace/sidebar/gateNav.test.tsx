import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { resetSkillsStore } from "../../skills/skillsStore";
import { SidebarNav } from "./SidebarChrome";

beforeEach(() => {
  resetSkillsStore();
  installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});

afterEach(() => {
  resetSkillsStore();
});

describe("Tools > Review gate in the left rail", () => {
  it("renders Review gate under a single Tools heading, links to #/gate, and marks aria-current when active", () => {
    const view = render(<SidebarNav route={{ name: "gate" }} ledger={false} />);

    expect(screen.getAllByText("Tools")).toHaveLength(1);
    const gateLink = screen.getByRole("link", { name: "Review gate" });
    expect(gateLink).toHaveAttribute("href", "#/gate");
    expect(gateLink).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: /Skills/ })).not.toHaveAttribute("aria-current");

    view.rerender(<SidebarNav route={{ name: "home" }} ledger={false} />);
    expect(screen.getByRole("link", { name: "Review gate" })).toHaveAttribute("href", "#/gate");
    expect(screen.getByRole("link", { name: "Review gate" })).not.toHaveAttribute("aria-current");
  });
});
