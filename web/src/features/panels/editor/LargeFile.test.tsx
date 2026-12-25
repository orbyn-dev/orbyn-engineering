import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Viewer } from "../files/FileViewer";
import { applyTabIndent } from "./CodeEditor";
import { EditorLoading } from "./EditorShell";
import { useEditorSessions } from "./editorSessions";
import { useWorkspace } from "../../../product/state/workspace";
import { mib } from "./LargeFile";

const MIB = 1_048_576;
const LOG = "data/export.log";
const CSV = "id,name,email\n1,Maya Chen,maya@example.com\n2,Jordan Blake,jordan@example.com\n";

/** What the service answers a read of a file over the plain cap: no content, no revision, the size and the cap. */
const paused = (size: number) => ({ path: "data/export.csv", content: "", revision: "", size, binary: false, truncated: true, max_bytes: 4 * MIB, read_only: false });
const whole = (size: number, over: object = {}) => ({ path: "data/export.csv", content: CSV, revision: "r1", size, binary: false, truncated: false, max_bytes: 4 * MIB, read_only: false, ...over });

/** The read route: a plain read gets `plain`, a read with `full=true` gets `full` (a status and a body). */
function serve(plain: object, full: { status: number; body: unknown }) {
  const urls: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      urls.push(url);
      return url.includes("full=true") ? new Response(JSON.stringify(full.body), { status: full.status }) : new Response(JSON.stringify(plain));
    }),
  );
  return urls;
}

function open(path = "data/export.csv") {
  return render(<Viewer threadId="t" tabId="tab" path={path} line={null} />);
}

beforeEach(() => {
  useEditorSessions.setState({ sessions: {}, locked: {} });
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo" } as never } });
});
afterEach(() => vi.restoreAllMocks());

it("editor-large: writes sizes in MiB with one decimal only when it has one", () => {
  expect(mib(Math.round(14.2 * MIB))).toBe("14.2 MiB");
  expect(mib(48 * MIB)).toBe("48 MiB");
  expect(mib(4 * MIB)).toBe("4 MiB");
});

it("editor-large: the paused file’s body line points at Open anyway, in plain words", async () => {
  serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB)) });
  open();
  expect(await screen.findByText("Nothing is shown until you open it in full.")).toBeInTheDocument();
  expect(screen.queryByText(/service answered truncated/)).not.toBeInTheDocument();
  expect(screen.queryByText(/No content/)).not.toBeInTheDocument();
});

it("editor-large: a file over 4 MiB opens nothing, says so and offers Open anyway", async () => {
  const urls = serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB)) });
  open();
  expect(await screen.findByText("Not opened · 14.2 MiB.")).toBeInTheDocument();
  expect(screen.getByText(/Over the 4 MiB limit, so nothing was read\. Open anyway loads the whole file\./)).toBeInTheDocument();
  expect(screen.getByText("Nothing is shown until you open it in full.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open anyway" })).toBeEnabled();
  expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  expect(screen.queryByText(/\bMB\b/)).not.toBeInTheDocument();
  // Nothing was read, so the bar says only what the path tells: no position, no line ending.
  expect(screen.getByText("CSV · UTF-8")).toBeInTheDocument();
  expect(screen.queryByText(/Ln 1, Col 1/)).not.toBeInTheDocument();
  // Nothing asks for the whole file until the person does.
  expect(urls.some((url) => url.includes("full=true"))).toBe(false);
});

it("editor-large: Open anyway reads the whole file, says it may be slow and leaves it editable", async () => {
  const urls = serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB)) });
  open(LOG);
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  const editor = await screen.findByRole("textbox", { name: "Edit data/export.log" });
  expect(editor).toHaveValue(CSV);
  expect(screen.getByText("Opened in full · 14.2 MiB.")).toBeInTheDocument();
  expect(screen.getByText(/It may be slow to edit\./)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Open anyway" })).not.toBeInTheDocument();
  expect(urls.filter((url) => url.includes("full=true"))).toHaveLength(1);
  expect(screen.getByText("Saved")).toBeInTheDocument();
  expect(screen.getByText(/Ln 1, Col 1/)).toBeInTheDocument();
});

it("editor-large: a file opened in full is read-only only when the service says read_only", async () => {
  serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB), { read_only: true }) });
  open(LOG);
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Opened in full · 14.2 MiB.")).toBeInTheDocument();
  expect(screen.getByRole("textbox", { name: "Read data/export.log" })).toHaveValue(CSV);
  expect(screen.queryByRole("textbox", { name: "Edit data/export.log" })).not.toBeInTheDocument();
  expect(screen.getByText("Read-only")).toBeInTheDocument();
});

it("editor-large: a CSV opened in full keeps its preview and wears the same notice", async () => {
  serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB)) });
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Opened in full · 14.2 MiB.")).toBeInTheDocument();
  expect(screen.getByText("Maya Chen")).toBeInTheDocument();
});

it("editor-large: a CSV opened in full and saved is read in full again, so the next save carries the new revision", async () => {
  const puts: { content: string; base_revision: string | null }[] = [];
  let saved = false;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (init?.method === "PUT") {
        const body = JSON.parse(String(init.body));
        puts.push(body);
        saved = true;
        return new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { content: body.content, revision: `r${puts.length + 1}` })));
      }
      if (!url.includes("full=true")) return new Response(JSON.stringify(paused(Math.round(14.2 * MIB))));
      return new Response(JSON.stringify(saved ? whole(Math.round(14.2 * MIB), { content: puts.at(-1)?.content, revision: `r${puts.length + 1}` }) : whole(Math.round(14.2 * MIB))));
    }),
  );
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Edit data/export.csv" }), "A");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toHaveLength(1));
  expect(puts[0]?.base_revision).toBe("r1");
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit data/export.csv" });
  expect(box).toHaveValue(puts[0]?.content);
  await userEvent.type(box, "B");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toHaveLength(2));
  expect(puts[1]?.base_revision).toBe("r2");
});

it("editor-large: a CSV saved after opening in full says when the full re-read fails and reads again on Try again", async () => {
  let fulls = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (init?.method === "PUT") {
        const body = JSON.parse(String(init.body));
        return new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { content: body.content, revision: "r2" })));
      }
      if (!url.includes("full=true")) return new Response(JSON.stringify(paused(Math.round(14.2 * MIB))));
      fulls += 1;
      if (fulls === 2) return new Response(JSON.stringify({ code: "internal", message: "The disk did not answer." }), { status: 500 });
      return new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { revision: fulls === 1 ? "r1" : "r2" })));
    }),
  );
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Edit data/export.csv" }), "A");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Could not read the whole file again");
  expect(alert).toHaveTextContent("The disk did not answer.");
  expect(alert).toHaveTextContent("may be out of date");
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  expect(fulls).toBe(3);
});

const move = (cwd: string) => act(() => useWorkspace.setState({ threads: { t: { id: "t", cwd } as never } }));

it("editor-large: a file opened in full in one checkout does not shadow the fresh read when the thread comes back to it", async () => {
  let plain = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (url.includes("full=true")) return new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { content: "OLD-FULL" })));
      plain += 1;
      if (plain === 1) return new Response(JSON.stringify(paused(Math.round(14.2 * MIB))));
      return new Response(JSON.stringify(whole(100, { content: plain === 2 ? "OTHER-CHECKOUT" : "FRESH-ON-DISK" })));
    }),
  );
  open(LOG);
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByRole("textbox", { name: "Edit data/export.log" })).toHaveValue("OLD-FULL");
  move("/other");
  expect(await screen.findByRole("textbox", { name: "Edit data/export.log" })).toHaveValue("OTHER-CHECKOUT");
  move("/repo");
  expect(await screen.findByRole("textbox", { name: "Edit data/export.log" })).toHaveValue("FRESH-ON-DISK");
  expect(screen.queryByText(/Opened in full/)).not.toBeInTheDocument();
});

it("editor-large: a full re-read that fails after the thread moved on is not shown on the file it moved to", async () => {
  let fail!: () => void;
  const late = new Promise<Response>((_, reject) => {
    fail = () => reject(new Error("The disk did not answer."));
  });
  let fulls = 0;
  let plain = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (init?.method === "PUT") return new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { revision: "r2" })));
      if (url.includes("full=true")) {
        fulls += 1;
        return fulls === 1 ? new Response(JSON.stringify(whole(Math.round(14.2 * MIB)))) : late;
      }
      plain += 1;
      return plain === 1 ? new Response(JSON.stringify(paused(Math.round(14.2 * MIB)))) : new Response(JSON.stringify(whole(100, { content: "id,name\n9,Other Person\n" })));
    }),
  );
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Edit data/export.csv" }), "A");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(fulls).toBe(2));
  move("/other");
  expect(await screen.findByText("Other Person")).toBeInTheDocument();
  await act(async () => fail());
  expect(screen.queryByText(/Could not read the whole file again/)).not.toBeInTheDocument();
  expect(screen.getByText("Other Person")).toBeInTheDocument();
});

it("editor-large: a CSV opened in full that the service says is read_only keeps Preview and Source and offers no Edit", async () => {
  serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB), { read_only: true }) });
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Opened in full · 14.2 MiB.")).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Preview" })).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Source" })).toBeInTheDocument();
  expect(screen.queryByRole("radio", { name: "Edit" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Save" })).not.toBeInTheDocument();
});

it("editor-large: a CSV opened in full in a locked worktree keeps Preview and Source and offers no Edit or Save", async () => {
  serve(paused(Math.round(14.2 * MIB)), { status: 200, body: whole(Math.round(14.2 * MIB)) });
  render(<Viewer threadId="t" tabId="tab" path="data/export.csv" line={null} locked />);
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Opened in full · 14.2 MiB.")).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Preview" })).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Source" })).toBeInTheDocument();
  expect(screen.queryByRole("radio", { name: "Edit" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Save" })).not.toBeInTheDocument();
});

/** A CSV opened in full at r1, saved once (the save answers r2), and a full re-read that `reread` answers. */
function savedThenReread(reread: () => Response | Promise<Response>) {
  const puts: { content: string; base_revision: string | null }[] = [];
  let fulls = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (init?.method === "PUT") {
        const body = JSON.parse(String(init.body));
        puts.push(body);
        return new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { content: body.content, revision: `r${puts.length + 1}` })));
      }
      if (!url.includes("full=true")) return new Response(JSON.stringify(paused(Math.round(14.2 * MIB))));
      fulls += 1;
      return fulls === 1 ? new Response(JSON.stringify(whole(Math.round(14.2 * MIB)))) : reread();
    }),
  );
  return puts;
}
const OTHER = "id,name\n9,Other Writer\n";

it("editor-large: a CSV changed by another writer before the re-read after a save shows their text and saves against their revision", async () => {
  const puts = savedThenReread(() => new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { content: OTHER, revision: "r3" }))));
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Edit data/export.csv" }), "A");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toHaveLength(1));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit data/export.csv" });
  await waitFor(() => expect(box).toHaveValue(OTHER));
  await userEvent.type(box, "B");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toHaveLength(2));
  expect(puts[1]).toMatchObject({ content: `${OTHER}B`, base_revision: "r3" });
});

it("editor-large: a draft with unsaved edits keeps its own revision when a newer full read arrives, so the save can be refused", async () => {
  let arrive!: () => void;
  const late = new Promise<Response>((done) => {
    arrive = () => done(new Response(JSON.stringify(whole(Math.round(14.2 * MIB), { content: OTHER, revision: "r3" }))));
  });
  const puts = savedThenReread(() => late);
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Edit data/export.csv" }), "A");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toHaveLength(1));
  await userEvent.click(await screen.findByRole("radio", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit data/export.csv" });
  await userEvent.type(box, "B");
  await act(async () => arrive());
  expect(box).toHaveValue(`${CSV}AB`);
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toHaveLength(2));
  expect(puts[1]).toMatchObject({ content: `${CSV}AB`, base_revision: "r2" });
});

it("editor-large: a file over 32 MiB is refused with file_too_large and offers nothing more", async () => {
  serve(paused(48 * MIB), { status: 413, body: { code: "file_too_large", message: "This file is too large to open here: 50331648 bytes, over the 33554432 byte limit." } });
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Too large to open here · 48 MiB.")).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("Over the 32 MiB limit (413 file_too_large).");
  expect(screen.getByText("This file can’t be opened here.")).toBeInTheDocument();
  expect(screen.queryByText(/No content/)).not.toBeInTheDocument();
  expect(screen.getByText("CSV · UTF-8")).toBeInTheDocument();
  expect(screen.queryByText(/Ln 1, Col 1/)).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Open anyway" })).not.toBeInTheDocument();
  expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
});

it("editor-large: the failed open’s body line points at Try again, and the paused line is gone", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (!url.includes("full=true")) return new Response(JSON.stringify(paused(Math.round(14.2 * MIB))));
      return new Response(JSON.stringify({ code: "internal", message: "The disk did not answer." }), { status: 500 });
    }),
  );
  open(LOG);
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Nothing is shown. Try again to open it in full.")).toBeInTheDocument();
  expect(screen.queryByText("Nothing is shown until you open it in full.")).not.toBeInTheDocument();
});

it("editor-large: a refusal that carries limit_bytes and size names the service's own limit, not 32 MiB", async () => {
  serve(paused(48 * MIB), { status: 413, body: { code: "file_too_large", message: "Too large.", detail: { limit_bytes: 16 * MIB, size: 20 * MIB } } });
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Too large to open here · 20 MiB.")).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("Over the 16 MiB limit (413 file_too_large).");
  expect(screen.queryByText(/32 MiB/)).not.toBeInTheDocument();
});

it("editor-large: a refusal with a limit_bytes that is not a positive number falls back to 32 MiB", async () => {
  serve(paused(48 * MIB), { status: 413, body: { code: "file_too_large", message: "Too large.", detail: { limit_bytes: "big", size: -1 } } });
  open();
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  expect(await screen.findByText("Too large to open here · 48 MiB.")).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("Over the 32 MiB limit (413 file_too_large).");
});

it("editor-large: an open in full that fails is shown with the reason and can be tried again", async () => {
  let answers = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (!url.includes("full=true")) return new Response(JSON.stringify(paused(Math.round(14.2 * MIB))));
      answers += 1;
      return answers === 1
        ? new Response(JSON.stringify({ code: "internal", message: "The disk did not answer." }), { status: 500 })
        : new Response(JSON.stringify(whole(Math.round(14.2 * MIB))));
    }),
  );
  open(LOG);
  await userEvent.click(await screen.findByRole("button", { name: "Open anyway" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Could not open the whole file");
  expect(alert).toHaveTextContent("The disk did not answer.");
  expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  expect(screen.queryByText(/Ln 1, Col 1/)).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("textbox", { name: "Edit data/export.log" })).toHaveValue(CSV);
  await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
});

it("applyTabIndent indents and outdents line 1 when start === 0 and value begins with a newline", () => {
  expect(applyTabIndent("\nabc", 0, 1, false)).toEqual({ next: "  \nabc", start: 2, end: 3 });
  expect(applyTabIndent("\nabc", 0, 4, false)).toEqual({ next: "  \n  abc", start: 2, end: 8 });
  expect(applyTabIndent("  \n  abc", 0, 8, true)).toEqual({ next: "\nabc", start: 0, end: 4 });
});

it("EditorLoading disables Find and Go to line buttons while loading", () => {
  render(<EditorLoading path="src/app.ts" />);
  expect(screen.getByRole("button", { name: /^Find/ })).toBeDisabled();
  expect(screen.getByRole("button", { name: /^Go to line/ })).toBeDisabled();
});
