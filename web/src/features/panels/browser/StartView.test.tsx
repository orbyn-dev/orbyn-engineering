import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StartView } from "./StartView";

function serve(servers: unknown[]) {
  vi.stubGlobal("fetch", async (path: string) => {
    const body = path.endsWith("/servers") ? servers : [];
    return new Response(JSON.stringify(body), { status: 200 });
  });
}
const view = () => render(<StartView threadId="t" onOpen={() => undefined} profile="" setProfile={() => undefined} isPrivate={false} />);

afterEach(() => vi.restoreAllMocks());

describe("the Browser start view's server list wording (R13)", () => {
  it("says servers running when the tab opened are listed, and never says automatically", async () => {
    serve([]);
    view();
    expect(await screen.findByText(/Browser-ready localhost servers running when you open this tab are listed here\./)).toBeInTheDocument();
    expect(screen.queryByText(/automatically/i)).not.toBeInTheDocument();
    expect(screen.queryByText("Listed when this tab opened. Open a new tab to look again.")).not.toBeInTheDocument();
  });

  it("with servers listed, drops the empty sentence and adds the one line under the list", async () => {
    serve([{ port: 5173, pid: 1, process: "vite", in_checkout: false }]);
    view();
    expect(await screen.findByText("Listed when this tab opened. Open a new tab to look again.")).toBeInTheDocument();
    expect(screen.getByRole("list", { name: "Local servers" })).toBeInTheDocument();
    expect(screen.queryByText(/running when you open this tab are listed here/)).not.toBeInTheDocument();
    expect(screen.queryByText(/automatically/i)).not.toBeInTheDocument();
  });
});
