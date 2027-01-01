import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../../api/types";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import type { CheckoutSearchResults } from "../../../../generated/CheckoutSearchResults";
import { Workbench } from "../../Workbench";
import { pruneProjectSessions, sessionFor } from "../../session/codeSession";
import { SearchTool } from "../CodeTools";

const mocks = vi.hoisted(() => ({
  tree: vi.fn(), read: vi.fn(), save: vi.fn(), search: vi.fn(),
  diff: vi.fn(), stage: vi.fn(), fileAction: vi.fn(), openOutside: vi.fn(),
}));

vi.mock("../../api", () => ({ checkoutApi: () => mocks, codeRoots: vi.fn() }));
vi.mock("../../../../lib/useLayout", () => ({ useLayoutWidth: () => "wide" }));
vi.mock("../useFileHandoff", () => ({
  useFileHandoff: () => ({ target: undefined, running: false, attach: vi.fn(), outside: vi.fn() }),
}));

const baseWorktree: ExplorerWorktree = {
  id: "wt-main", path: "/workspace", branch: "main", name: "app", checkout_revision: "rev",
  is_main: true, detached: false, head: "abc", is_subfolder: false,
  read_only: false, read_only_reason: null, dirty: null, threads: [],
};

const makeFile = (path: string, content: string, overrides: Partial<FileContent> = {}): FileContent => ({
  path, content, revision: "r1", read_only: false,
  size: content.length, max_bytes: 1024 * 1024, binary: false, truncated: false,
  ...overrides,
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
let seq = 0;

async function openConfirmDialog(path = "src/a.ts") {
  fireEvent.change(screen.getByLabelText("Find in files"), { target: { value: "needle" } });
  await screen.findByTitle(path);
  fireEvent.change(screen.getByLabelText("Replace with"), { target: { value: "REPL" } });
  fireEvent.click(screen.getByRole("button", { name: "Replace all" }));
  return screen.findByRole("dialog", { name: "Replace all matches?" });
}

beforeEach(() => {
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  vi.resetAllMocks();
  mocks.tree.mockResolvedValue({ entries: [] });
  mocks.read.mockImplementation(async (path: string) => makeFile(path, "const x = needle;\n"));
  mocks.save.mockImplementation(async ({ path, content }: { path: string; content: string }) =>
    makeFile(path, content, { revision: "r2" }));
  mocks.search.mockResolvedValue({ hits: [], truncated: false });
  mocks.diff.mockResolvedValue([]);
  mocks.openOutside.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  pruneProjectSessions(new Set());
  if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
});

describe("Search Replace all scope binding and mid-run lock guards", () => {
  it("invalidates confirmation when refresh changes target path with same count and requires renewed confirmation", async () => {
    const session = sessionFor({ projectId: `scope-path-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.search.mockResolvedValueOnce({ hits: [{ path: "src/a.ts", line: 1, text: "const x = needle;" }], truncated: false });

    render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    const dialog = await openConfirmDialog("src/a.ts");
    expect(within(dialog).getByText("src/a.ts")).toBeVisible();

    const pendingRefresh = deferred<CheckoutSearchResults>();
    mocks.search.mockImplementationOnce(() => pendingRefresh.promise);
    act(() => { session.refresh(); });

    // Intermediate loading keeps confirm disabled and refuses execution.
    expect(await within(dialog).findByText("Refreshing search results…")).toBeVisible();
    const confirmBtn = within(dialog).getByRole("button", { name: "Replace all" });
    expect(confirmBtn).toBeDisabled();
    fireEvent.click(confirmBtn);
    expect(mocks.read).not.toHaveBeenCalled();
    expect(mocks.save).not.toHaveBeenCalled();

    // Refresh settles with different path src/b.ts at the same file and match count.
    await waitFor(() => expect(mocks.search).toHaveBeenCalledTimes(2));
    await act(async () => {
      pendingRefresh.resolve({ hits: [{ path: "src/b.ts", line: 1, text: "const x = needle;" }], truncated: false });
    });

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Replace all matches?" })).toBeNull());
    expect(screen.getByRole("alert")).toHaveTextContent(/Search results changed/);
    expect(mocks.save).not.toHaveBeenCalled();

    // Renewed confirmation for src/b.ts executes cleanly.
    fireEvent.click(screen.getByRole("button", { name: "Replace all" }));
    const renewed = await screen.findByRole("dialog", { name: "Replace all matches?" });
    expect(within(renewed).getByText("src/b.ts")).toBeVisible();
    await act(async () => { fireEvent.click(within(renewed).getByRole("button", { name: "Replace all" })); });
    await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(1));
    expect(mocks.save).toHaveBeenCalledWith({ path: "src/b.ts", content: "const x = REPL;\n", base_revision: "r1" });
  });

  it("invalidates confirmation when a pending refresh fails", async () => {
    const session = sessionFor({ projectId: `scope-err-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.search.mockResolvedValueOnce({ hits: [{ path: "src/a.ts", line: 1, text: "const x = needle;" }], truncated: false });

    render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    await openConfirmDialog("src/a.ts");

    const pendingRefresh = deferred<CheckoutSearchResults>();
    mocks.search.mockImplementationOnce(() => pendingRefresh.promise);
    act(() => { session.refresh(); });
    await waitFor(() => expect(mocks.search).toHaveBeenCalledTimes(2));
    await act(async () => { pendingRefresh.reject(new Error("Search service offline")); });

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Replace all matches?" })).toBeNull());
    expect(screen.getByRole("alert")).toHaveTextContent(/Search results could not be refreshed/);
    await waitFor(() => expect(screen.getByLabelText("Find in files")).toHaveFocus());
    expect(mocks.save).not.toHaveBeenCalled();
  });

  it("invalidates confirmation when query, replacement, or search options change", async () => {
    const session = sessionFor({ projectId: `scope-opts-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.search.mockResolvedValue({ hits: [{ path: "src/a.ts", line: 1, text: "const x = needle;" }], truncated: false });

    render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    await openConfirmDialog("src/a.ts");

    // 1. Changing query invalidates confirmation.
    act(() => { session.store.setState({ query: "needle2" }); });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Replace all matches?" })).toBeNull());
    expect(screen.getByRole("alert")).toHaveTextContent(/Search criteria changed/);

    act(() => { session.store.setState({ query: "needle" }); });
    await screen.findByTitle("src/a.ts");

    // 2. Changing replacement invalidates confirmation.
    fireEvent.click(screen.getByRole("button", { name: "Replace all" }));
    await screen.findByRole("dialog", { name: "Replace all matches?" });
    fireEvent.change(screen.getByLabelText("Replace with"), { target: { value: "OTHER" } });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Replace all matches?" })).toBeNull());

    // 3. Changing options invalidates confirmation.
    fireEvent.click(screen.getByRole("button", { name: "Replace all" }));
    await screen.findByRole("dialog", { name: "Replace all matches?" });
    fireEvent.click(screen.getByRole("button", { name: "Match case" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Replace all matches?" })).toBeNull());
    expect(mocks.save).not.toHaveBeenCalled();
  });

  it("stops cleanly and leaves open buffers untouched when host locks during a delayed first read", async () => {
    const session = sessionFor({ projectId: `lock-mid-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const firstRead = deferred<FileContent>();
    mocks.read.mockImplementation((path: string) => {
      if (path === "src/open.ts") return Promise.resolve(makeFile("src/open.ts", "const open = needle;\n"));
      if (path === "src/unopened.ts") return firstRead.promise;
      return Promise.resolve(makeFile(path, ""));
    });
    mocks.search.mockResolvedValue({
      hits: [{ path: "src/unopened.ts", line: 1, text: "const first = needle;" }, { path: "src/open.ts", line: 1, text: "const open = needle;" }],
      truncated: false,
    });
    await session.open("src/open.ts", true);
    session.store.setState({ tool: "Search", query: "needle" });
    const { rerender } = render(<Workbench session={session} row={baseWorktree} git={false} refreshed={0} refreshCheckout={vi.fn()} />);
    await screen.findByTitle("src/unopened.ts");
    fireEvent.change(screen.getByLabelText("Replace with"), { target: { value: "REPL" } });
    fireEvent.click(screen.getByRole("button", { name: "Replace all" }));
    const dialog = await screen.findByRole("dialog", { name: "Replace all matches?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace all" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace all" }));
    await waitFor(() => expect(mocks.read).toHaveBeenCalledWith("src/unopened.ts", undefined, true));
    expect(mocks.read.mock.calls.filter(([path]) => path === "src/unopened.ts")).toHaveLength(1);

    // Active run starts on checkout -> host locks while first read is pending.
    rerender(<Workbench session={session} row={{ ...baseWorktree, threads: [{ id: "t1", title: "Agent run", running: true }] }} git={false} refreshed={0} refreshCheckout={vi.fn()} />);
    await act(async () => { firstRead.resolve(makeFile("src/unopened.ts", "const first = needle;\n", { read_only: true })); });

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Replace all matches?" })).toBeNull());
    expect(mocks.save).not.toHaveBeenCalled();
    expect(session.find("src/open.ts")?.text).toBe("const open = needle;\n");
    expect(screen.getByRole("alert")).toHaveTextContent(/Checkout became read-only/);
    expect(screen.getByText(/Replaced 0 matches in 0 files \(2 skipped\)/)).toBeVisible();
  });

  it("stops before saving or mutating remaining buffers when SearchPanel unmounts mid-read", async () => {
    const session = sessionFor({ projectId: `unmount-mid-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    const firstRead = deferred<FileContent>();
    mocks.read.mockImplementation((path: string) => {
      if (path === "src/open.ts") return Promise.resolve(makeFile("src/open.ts", "const open = needle;\n"));
      return firstRead.promise;
    });
    mocks.search.mockResolvedValue({
      hits: [{ path: "src/unopened.ts", line: 1, text: "const first = needle;" }, { path: "src/open.ts", line: 1, text: "const open = needle;" }],
      truncated: false,
    });
    await session.open("src/open.ts", true);
    const { unmount } = render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    const dialog = await openConfirmDialog("src/unopened.ts");
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace all" }));
    await waitFor(() => expect(mocks.read).toHaveBeenCalledWith("src/unopened.ts", undefined, true));
    unmount();
    await act(async () => { firstRead.resolve(makeFile("src/unopened.ts", "const first = needle;\n")); });
    expect(mocks.save).not.toHaveBeenCalled();
    expect(session.find("src/open.ts")?.text).toBe("const open = needle;\n");
  });

  it("disables confirmation apply and retains query when checkout locks while dialog is open", async () => {
    const session = sessionFor({ projectId: `lock-open-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.search.mockResolvedValue({ hits: [{ path: "src/a.ts", line: 1, text: "const x = needle;" }], truncated: false });

    const { rerender } = render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    const dialog = await openConfirmDialog("src/a.ts");

    rerender(<SearchTool session={session} locked={true} reveal={vi.fn()} />);
    expect(within(dialog).getByRole("button", { name: "Replace all" })).toBeDisabled();
    expect(within(dialog).getByRole("alert")).toHaveTextContent("This checkout is read-only.");
    expect(session.store.getState().query).toBe("needle");
    expect(mocks.save).not.toHaveBeenCalled();
  });

  it("succeeds normally when scope is unchanged across open buffers and unopened files", async () => {
    const session = sessionFor({ projectId: `normal-all-${++seq}`, worktreeId: "wt-main", revision: "rev" });
    mocks.read.mockImplementation(async (path: string) => {
      if (path === "src/open.ts") return makeFile("src/open.ts", "needle one\n");
      if (path === "src/disk.ts") return makeFile("src/disk.ts", "needle two\n");
      return makeFile(path, "");
    });
    mocks.search.mockResolvedValue({
      hits: [{ path: "src/open.ts", line: 1, text: "needle one" }, { path: "src/disk.ts", line: 1, text: "needle two" }],
      truncated: false,
    });

    await session.open("src/open.ts", true);
    render(<SearchTool session={session} locked={false} reveal={vi.fn()} />);
    const dialog = await openConfirmDialog("src/disk.ts");
    expect(within(dialog).getByText("src/open.ts, src/disk.ts")).toBeVisible();

    await act(async () => { fireEvent.click(within(dialog).getByRole("button", { name: "Replace all" })); });
    await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(1));
    expect(mocks.save).toHaveBeenCalledWith({ path: "src/disk.ts", content: "REPL two\n", base_revision: "r1" });
    expect(session.find("src/open.ts")?.text).toBe("REPL one\n");
    expect(screen.getByText("Replaced 2 matches in 2 files")).toBeVisible();
  });
});
